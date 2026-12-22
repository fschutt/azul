use super::*;

#[test]
fn every_account_number_has_four_digits() {
    let numbers = [
        EQUIPMENT,
        GWG,
        POOL,
        BANK,
        CLEARING,
        INPUT_VAT_19,
        INPUT_VAT_13B,
        OUTPUT_VAT_19,
        OUTPUT_VAT_13B,
        OUTPUT_VAT_OSS,
        SUBSCRIBED_CAPITAL,
        LEGAL_RESERVE,
        REVENUE_19,
        REVENUE_OSS,
        DEPRECIATION,
        DEPRECIATION_GWG,
        DEPRECIATION_POOL,
        CORP_TAX,
        TRADE_TAX,
        OPENING,
    ];
    for n in numbers {
        assert!(n.len() == 4 && n.bytes().all(|b| b.is_ascii_digit()), "{n}");
    }
}
