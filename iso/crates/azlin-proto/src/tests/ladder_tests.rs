//! The ladder function: the price of n GB is the competitors' price minus an undercut, never
//! below the price where profit is zero at the assumed fill, on price points, rising with the
//! size and cheaper per GB the more is bought.

use crate::ladder::*;

const TB: u64 = 1_000_000_000_000;

fn defaults() -> (LadderParams, Competitors) {
    (LadderParams::default(), seed_competitors())
}

fn row(rows: &[Price], gb: u32) -> &Price {
    rows.iter().find(|r| r.size_gb == gb).expect("row")
}

#[test]
fn a_size_reads_as_people_write_it() {
    assert_eq!(size_id(50), "50GB");
    assert_eq!(size_id(1000), "1TB");
    assert_eq!(size_id(1050), "1050GB");
    assert_eq!(size_id(20_000), "20TB");
    assert_eq!(parse_size(" 1 tb "), Some(1000));
    assert_eq!(parse_size("1050GB"), Some(1050));
    assert_eq!(parse_size("100gb"), Some(100));
    assert_eq!(parse_size("1.5TB"), None);
    assert_eq!(parse_size("TB"), None);
    assert_eq!(parse_size("0GB"), None);
    assert_eq!(parse_size("99999999999TB"), None, "no overflow");
    // nine digits pass the length guard: the GB that do not fit a u32 are refused by the
    // conversion itself (TESTREVIEW27 ladder_tests.rs:18), the largest that fit are read
    assert_eq!(
        parse_size("4294968TB"),
        None,
        "4,294,968,000 GB is past u32"
    );
    assert_eq!(parse_size("4294967TB"), Some(4_294_967_000));
    assert_eq!(parse_size("4294967295GB"), None, "ten digits");
}

#[test]
fn the_envelope_is_the_cheapest_plan_at_least_as_big() {
    let c = seed_competitors();
    assert_eq!(c.validate(), Ok(()));
    let at = |gb: u32, period: Period| c.envelope(gb, period, "EUR").map(|(cents, _)| cents);
    assert_eq!(at(50, Period::Month), Some(99), "iCloud 50 GB");
    assert_eq!(at(150, Period::Month), Some(199), "Filen Pro I 200 GiB");
    assert_eq!(at(300, Period::Month), Some(399), "Filen Pro II 500 GiB");
    assert_eq!(at(2500, Period::Month), Some(2199), "Google 5 TB");
    assert_eq!(at(11_000, Period::Month), Some(5999), "iCloud 12 TB");
    assert_eq!(at(13_000, Period::Month), None, "nobody sells more");
    assert_eq!(at(50, Period::Year), Some(1199), "Filen Starter 100 GiB");
    assert_eq!(at(150, Period::Year), Some(1999), "Filen Pro I 200 GiB");
    assert_eq!(at(10_000, Period::Year), Some(29_999), "pCloud 10 TB");
    assert_eq!(at(10_050, Period::Year), Some(39_999), "Filen Pro X 10 TiB");
    assert_eq!(at(11_000, Period::Year), None);
    let (_, plan) = c.envelope(10_000, Period::Month, "EUR").expect("10 TB");
    assert_eq!((plan.provider.as_str(), plan.size_gb), ("pCloud", 10_000));
    assert_eq!(c.envelope(50, Period::Month, "USD"), None, "no USD plans");
}

#[test]
fn price_points_end_in_the_endings() {
    let e = [49, 99];
    assert_eq!(point_down(74_250_000, &e), Some(49));
    assert_eq!(point_up(74_250_000, &e), Some(99));
    assert_eq!(point_nearest(74_250_000, &e), 99, "24.75 against 25.25");
    assert_eq!(point_nearest(149_250_000, &e), 149);
    assert_eq!(point_nearest(124_000_000, &e), 99, "a tie goes down");
    assert_eq!(point_down(30_000_000, &e), None, "below the first point");
    assert_eq!(point_up(29_690_000_000, &e), Some(29_699));
    assert_eq!(point_down(29_999_000_000, &e), Some(29_999));
}

/// TESTREVIEW27 (ladder_tests.rs:54): the micro-cent edges of the price points - exactly on a
/// point, one micro-cent over or under it - and endings other than the default ones.
#[test]
fn price_points_at_their_micro_cent_edges_and_other_endings() {
    let e = [49, 99];
    assert_eq!(point_up(49_000_000, &e), Some(49), "exactly on a point");
    assert_eq!(point_up(49_000_001, &e), Some(99), "one micro-cent over");
    assert_eq!(point_up(48_999_999, &e), Some(49));
    assert_eq!(point_down(49_000_000, &e), Some(49));
    assert_eq!(
        point_down(48_999_999, &e),
        None,
        "one micro-cent under the first point"
    );
    assert_eq!(point_down(98_999_999, &e), Some(49));
    assert_eq!(point_down(99_000_000, &e), Some(99));
    // whole euros and halves
    let half = [0, 50];
    assert_eq!(point_up(1_000_001, &half), Some(50));
    assert_eq!(point_down(149_999_999, &half), Some(100));
    assert_eq!(point_up(150_000_001, &half), Some(200));
    assert_eq!(point_down(0, &half), Some(0));
    // one ending only
    let one = [95];
    assert_eq!(point_down(94_000_000, &one), None);
    assert_eq!(point_down(194_000_000, &one), Some(95));
    assert_eq!(point_up(96_000_000, &one), Some(195));
    assert_eq!(point_up(95_000_000, &one), Some(95));
}

#[test]
fn the_floor_is_the_price_where_profit_is_zero_at_the_floor_fill() {
    let (p, _) = defaults();
    assert_eq!(floor_cents(50, Period::Month, &p), 61);
    assert_eq!(floor_cents(1000, Period::Year, &p), 3193);
    let at_floor = margin(1000, 3193, Period::Year, p.fill_floor_permille, 675, &p);
    assert!(
        (0..=1).contains(&at_floor.cents_month),
        "{at_floor:?}: zero at the floor fill"
    );
    // a margin on top of the floor raises it
    let mut strict = p.clone();
    strict.fill_floor_permille = 1000;
    strict.floor_margin_permille = 80;
    let f = floor_cents(1000, Period::Month, &strict);
    let m = margin(1000, f, Period::Month, 1000, 675, &strict);
    assert!(m.permille >= 79, "{m:?}");
}

#[test]
fn the_default_ladder_matches_or_undercuts_every_competitor_up_to_ten_tb() {
    let (p, c) = defaults();
    assert_eq!(p.validate(), Ok(()));
    let rows = table(&p, &c, p.max_gb).expect("table");
    assert_eq!(rows.len(), (p.max_gb / p.step_gb) as usize);
    let month = |gb: u32| row(&rows, gb).month_cents;
    assert_eq!(month(50), 99, "iCloud's 50 GB, the floor allows no less");
    assert_eq!(month(100), 149, "25 % under Google's 1.99");
    assert_eq!(
        month(1000),
        649,
        "550 GB's price per GB (3.49), one point up; Filen's 2 TiB is 8.99"
    );
    assert_eq!(
        month(5000),
        1999,
        "2 TB's price per GB (7.99), one point up; Google's 5 TB is 21.99"
    );
    assert_eq!(month(10_000), 2999, "pCloud's 10 TB, the riskiest point");
    for gb in standard_sizes(&p, &c) {
        if gb > 10_000 {
            continue;
        }
        let r = row(&rows, gb);
        if let Some((e, _)) = c.envelope(gb, Period::Month, "EUR") {
            assert!(
                r.month_cents <= e,
                "{gb} GB a month: {} over {e}",
                r.month_cents
            );
        }
        if let Some((e, _)) = c.envelope(gb, Period::Year, "EUR") {
            assert!(
                r.year_cents <= e,
                "{gb} GB a year: {} over {e}",
                r.year_cents
            );
        }
    }
}

#[test]
fn every_price_rises_with_the_size_falls_per_gb_and_covers_the_floor() {
    let (p, c) = defaults();
    let rows = table(&p, &c, p.max_gb).expect("table");
    for (i, r) in rows.iter().enumerate() {
        assert!(r.month_cents >= r.floor_month_cents, "{} GB", r.size_gb);
        assert!(r.year_cents >= r.floor_year_cents, "{} GB", r.size_gb);
        for cents in [r.month_cents, r.year_cents] {
            assert!(
                [49, 99].contains(&(cents % 100)),
                "{} GB: {cents}",
                r.size_gb
            );
        }
        assert!(
            r.year_cents <= 12 * r.month_cents + 50,
            "{} GB: a year costs no more than twelve months",
            r.size_gb
        );
        let Some(prev) = i.checked_sub(1).and_then(|j| rows.get(j)) else {
            continue;
        };
        assert!(r.month_cents >= prev.month_cents, "{} GB", r.size_gb);
        assert!(r.year_cents >= prev.year_cents, "{} GB", r.size_gb);
        // per GB never more than one price point above any smaller size
        for m in &rows[..i] {
            for (pn, pm) in [(r.month_cents, m.month_cents), (r.year_cents, m.year_cents)] {
                let lhs = i128::from(pn) * i128::from(m.size_gb);
                let rhs = i128::from(r.size_gb) * i128::from(pm) + 50 * i128::from(m.size_gb);
                assert!(lhs <= rhs, "{} GB against {} GB", r.size_gb, m.size_gb);
            }
        }
    }
}

#[test]
fn the_price_of_n_gb_is_its_row_and_only_whole_steps_are_sold() {
    let (p, c) = defaults();
    let rows = table(&p, &c, 2000).expect("table");
    let r = row(&rows, 1050);
    assert_eq!(
        price_for(1050, Period::Month, "EUR", &p, &c),
        Ok(r.month_cents)
    );
    assert_eq!(
        price_for(1050, Period::Year, "EUR", &p, &c),
        Ok(r.year_cents)
    );
    assert_eq!(
        price_for(1025, Period::Month, "EUR", &p, &c),
        Err(LadderError::NotAStep(1025))
    );
    assert_eq!(
        price_for(0, Period::Month, "EUR", &p, &c),
        Err(LadderError::NotAStep(0))
    );
    assert_eq!(
        price_for(p.max_gb + p.step_gb, Period::Month, "EUR", &p, &c),
        Err(LadderError::TooLarge(p.max_gb + p.step_gb))
    );
    assert!(matches!(
        price_for(1000, Period::Month, "USD", &p, &c),
        Err(LadderError::Currency(_))
    ));
}

#[test]
fn the_same_inputs_give_the_same_prices_on_every_platform() {
    assert_eq!(log2_q32(1), 0);
    assert_eq!(log2_q32(2), 1 << 32);
    assert_eq!(log2_q32(1024), 10 << 32);
    // log2(3) = 1.584962500721156: Q32 truncated
    assert_eq!(log2_q32(3), 6_807_362_105);
    // the whole default table, pinned: a pure function compared with itself on one platform
    // could not fail (TESTREVIEW27 ladder_tests.rs:225); a platform, a toolchain or a change
    // that prices one cent differently anywhere on the grid changes this digest
    let (p, c) = defaults();
    let rows = table(&p, &c, p.max_gb).expect("table");
    let text: String = rows
        .iter()
        .map(|r| {
            format!(
                "{} {} {} {} {}\n",
                r.size_gb, r.month_cents, r.year_cents, r.floor_month_cents, r.floor_year_cents
            )
        })
        .collect();
    assert_eq!(
        crate::sigv4::sha256_hex(text.as_bytes()),
        DEFAULT_TABLE_SHA256,
        "the default table ({} rows) prices differently",
        rows.len()
    );
}

/// SHA-256 of the default table's rows (`size month year floor_month floor_year`, one a line).
const DEFAULT_TABLE_SHA256: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// TESTREVIEW27 ladder_tests.rs:117: the golden values above come from the mirror, a
/// transliteration of the same code; checked against the competitors themselves at the standard
/// tiers only. Here every grid size up to 10 TB is priced at or under the cheapest competitor
/// plan at least as big, unless its floor is above that plan, and then at the floor's price
/// point exactly; and every price is the lowest price point at or above its floor or no higher
/// than the competitor (never above both).
#[test]
fn every_grid_size_up_to_ten_tb_matches_or_undercuts_its_competitor_or_sits_at_its_floor() {
    let (p, c) = defaults();
    let rows = table(&p, &c, p.max_gb).expect("table");
    let mut checked = 0;
    for r in rows.iter().filter(|r| r.size_gb <= 10_000) {
        for (period, cents, floor) in [
            (Period::Month, r.month_cents, r.floor_month_cents),
            (Period::Year, r.year_cents, r.floor_year_cents),
        ] {
            let floor_point = point_up(i128::from(floor) * 1_000_000, &p.endings).expect("a point");
            assert!(
                cents >= floor_point,
                "{} GB {period:?}: {cents} under its floor's point {floor_point}",
                r.size_gb
            );
            if let Some((e, _)) = c.envelope(r.size_gb, period, "EUR") {
                assert!(
                    cents <= e || cents == floor_point,
                    "{} GB {period:?}: {cents} over the competitor's {e} and not at its floor's point {floor_point}",
                    r.size_gb
                );
                checked += 1;
            }
        }
    }
    assert!(
        checked >= 300,
        "only {checked} grid prices had a competitor to check"
    );
}

#[test]
fn a_higher_floor_fill_lifts_the_big_sizes_above_pcloud() {
    let (mut p, c) = defaults();
    p.fill_floor_permille = 1000;
    let ten = price_for(10_000, Period::Month, "EUR", &p, &c).expect("10 TB");
    assert!(ten > 2999, "{ten}");
    let m = margin(10_000, ten, Period::Month, 1000, 675, &p);
    assert!(m.cents_month >= 0, "{m:?}: no loss at 100 % fill");
}

#[test]
fn the_riskiest_point_shows_its_loss_at_full_fill_per_stage() {
    let (p, _) = defaults();
    let stage0 = stage_cost("0").expect("stage 0");
    let stage1 = stage_cost("1'").expect("stage 1'");
    assert_eq!(stage0.cents_per_tb_month, 675);
    assert_eq!(stage1.cents_per_tb_month, 472);
    let lost0 = margin(
        10_000,
        2999,
        Period::Month,
        1000,
        stage0.cents_per_tb_month,
        &p,
    );
    let lost1 = margin(
        10_000,
        2999,
        Period::Month,
        1000,
        stage1.cents_per_tb_month,
        &p,
    );
    assert_eq!(lost0.cents_month, -4315, "about 43 EUR a month on stage 0");
    assert_eq!(lost1.cents_month, -2285, "about 23 EUR on stage 1'");
    let low = margin(
        10_000,
        2999,
        Period::Month,
        300,
        stage0.cents_per_tb_month,
        &p,
    );
    assert!(low.cents_month > 0, "{low:?}");
    let (p, c) = defaults();
    let rows = table(&p, &c, p.max_gb).expect("table");
    let worst = worst_case(&rows, 128 * TB, stage0.cents_per_tb_month, &p).expect("worst");
    assert!(worst.per_tb_cents_month <= -431, "{worst:?}");
    assert!(worst.sold_out_cents_month <= 128 * -4315 / 10, "{worst:?}");
}

#[test]
fn the_frozen_tiers_are_the_table_at_the_chosen_sizes() {
    let (p, c) = defaults();
    let frozen = freeze(&p, &c).expect("freeze");
    let sizes: Vec<u32> = frozen.iter().map(|r| r.size_gb).collect();
    assert_eq!(
        sizes,
        [50, 100, 200, 500, 1000, 2000, 3000, 5000, 6000, 10_000, 12_000, 20_000]
    );
    let rows = table(&p, &c, p.max_gb).expect("table");
    for f in &frozen {
        assert_eq!(f, row(&rows, f.size_gb), "{} GB", f.size_gb);
    }
    let mut odd = p.clone();
    odd.sizes_gb.push(1025);
    assert!(odd.validate().is_err(), "a tier is a whole number of steps");
}

/// TESTREVIEW27 (ladder_tests.rs:256): what `validate` refuses beyond a tier that is no step -
/// each refusal on its own, its bound itself still taken.
#[test]
fn a_ladders_inputs_out_of_bounds_are_refused_each_on_its_own() {
    let (p, c) = defaults();
    let why = |r: Result<(), LadderError>| format!("{:?}", r.err());
    // the competitors' table: a plan of no size (the envelope divides by it), a price past the cap
    let mut c2 = c.clone();
    c2.plans[0].size_gb = 0;
    assert!(
        why(c2.validate()).contains("no size"),
        "{}",
        why(c2.validate())
    );
    let mut c2 = c.clone();
    c2.plans[0].month_cents = Some(MAX_CENTS + 1);
    assert!(
        why(c2.validate()).contains("out of range"),
        "{}",
        why(c2.validate())
    );
    let mut c2 = c.clone();
    c2.plans[0].month_cents = Some(MAX_CENTS);
    assert_eq!(c2.validate(), Ok(()), "the cap itself");
    // the parameters: one step past the grid's length
    let mut p2 = p.clone();
    p2.step_gb = 10;
    p2.max_gb = 10 * (MAX_STEPS + 1);
    assert!(
        why(p2.validate()).contains("steps"),
        "{}",
        why(p2.validate())
    );
    let mut p2 = p.clone();
    p2.step_gb = 10;
    p2.max_gb = 10 * MAX_STEPS;
    assert!(
        !why(p2.validate()).contains("at most"),
        "{}",
        why(p2.validate())
    );
    // endings out of order, or past 99 cents
    for endings in [vec![99, 49], vec![49, 49], vec![49, 100]] {
        let mut p2 = p.clone();
        p2.endings = endings.clone();
        assert!(why(p2.validate()).contains("endings"), "{endings:?}");
    }
    let mut p2 = p.clone();
    p2.endings = vec![0, 99];
    assert_eq!(p2.validate(), Ok(()), "0 and 99 are endings");
    // an undercut of more than 90 %
    assert!(!p.undercut.is_empty(), "the default ladder undercuts");
    let mut p2 = p.clone();
    p2.undercut[0].permille = 901;
    assert!(
        why(p2.validate()).contains("undercut"),
        "{}",
        why(p2.validate())
    );
    let mut p2 = p.clone();
    p2.undercut[0].permille = 900;
    assert_eq!(p2.validate(), Ok(()), "900 is the bound");
}

#[test]
fn a_scenario_adds_up_and_knows_when_the_server_is_sold_out() {
    let (p, c) = defaults();
    let rows = freeze(&p, &c).expect("freeze");
    let stage0 = stage_cost("0").expect("stage 0");
    let mix = [Share {
        size_gb: 1000,
        permille: 1000,
    }];
    let s = scenario(&rows, &mix, 100, 0, 300, stage0, &p);
    assert_eq!(s.revenue_cents_month, 54_538, "100 x 6.49 without VAT");
    let parts =
        s.revenue_cents_month - s.fees_cents_month - s.support_cents_month - s.infra_cents_month;
    assert!((parts - s.profit_cents_month).abs() <= 1, "{s:?}");
    assert_eq!(s.sold_quota_gb, 100_000);
    assert_eq!(s.stored_gb, 30_000);
    assert_eq!(s.sold_out_customers, 128, "128 TB of 1 TB accounts");
    let nobody = scenario(&rows, &mix, 0, 0, 300, stage0, &p);
    assert_eq!(
        nobody.profit_cents_month,
        -(stage0.fixed_cents_month + OTHER_FIXED_CENTS_MONTH)
    );
}
