use super::*;

/// TAX-PLAN §5's table: each tier price, and its VAT at 19 (DE), 20 (FR), 25.5 (FI), 27 (HU) and
/// 17 (LU) per cent.
const TABLE: [(Cents, [Cents; 5]); 9] = [
    (99, [16, 17, 20, 21, 14]),
    (299, [48, 50, 61, 64, 43]),
    (499, [80, 83, 101, 106, 73]),
    (899, [144, 150, 183, 191, 131]),
    (1999, [319, 333, 406, 425, 290]),
    (3499, [559, 583, 711, 744, 508]),
    (990, [158, 165, 201, 210, 144]),
    (4990, [797, 832, 1014, 1061, 725]),
    (34990, [5587, 5832, 7110, 7439, 5084]),
];

const RATES: [u32; 5] = [190, 200, 255, 270, 170];

#[test]
fn every_tier_price_splits_as_the_plans_table_says() {
    for (gross, vats) in TABLE {
        for (rate, vat) in RATES.iter().zip(vats) {
            let split = split_gross(gross, *rate);
            assert_eq!(split.vat, vat, "{gross} at {rate}");
            assert_eq!(split.net, gross - vat, "{gross} at {rate}");
            assert_eq!(split.gross, gross);
            assert_eq!(vat_in_gross(gross, *rate), vat);
        }
    }
}

#[test]
fn a_reversal_mirrors_its_sale_to_the_cent() {
    for (gross, _) in TABLE {
        for rate in RATES {
            let sale = split_gross(gross, rate);
            let back = split_gross(-gross, rate);
            assert_eq!(back.gross, -sale.gross);
            assert_eq!(back.net, -sale.net, "{gross} at {rate}");
            assert_eq!(back.vat, -sale.vat, "{gross} at {rate}");
        }
    }
}

#[test]
fn a_half_cent_rounds_away_from_zero() {
    assert_eq!(div_round(5, 10), 1);
    assert_eq!(div_round(-5, 10), -1);
    assert_eq!(div_round(4, 10), 0);
    assert_eq!(div_round(-4, 10), 0);
    assert_eq!(div_round(15, 10), 2);
    assert_eq!(div_round(-15, 10), -2);
    assert_eq!(div_round(0, 7), 0);
    // at an (artificial) 100 % the VAT of 99 cents is exactly 49.5 cents
    assert_eq!(vat_in_gross(99, 1000), 50);
    assert_eq!(vat_in_gross(-99, 1000), -50);
    assert_eq!(split_gross(0, 190), Split::default());
    assert_eq!(split_gross(499, 0).vat, 0, "no VAT outside the EU");
}

#[test]
fn amounts_and_rates_print_as_the_csv_and_datev_want_them() {
    assert_eq!(euros(4990), "49.90");
    assert_eq!(euros(-83), "-0.83");
    assert_eq!(euros(5), "0.05");
    assert_eq!(euros(-5), "-0.05");
    assert_eq!(euros(0), "0.00");
    assert_eq!(euros(123_456_789), "1234567.89");
    assert_eq!(euros_comma(4990), "49,90");
    assert_eq!(euros_comma(-4990), "49,90", "unsigned: DATEV has S / H");
    assert_eq!(whole_euros(4193), 41);
    assert_eq!(whole_euros(-4193), -41);
    assert_eq!(whole_euros(99), 0);
    assert_eq!(rate_text(255), "25.50");
    assert_eq!(rate_text(190), "19.00");
    assert_eq!(rate_text(55), "5.50");
    assert_eq!(rate_text(0), "0.00");
    assert_eq!(rate_text_comma(200), "20,00");
}
