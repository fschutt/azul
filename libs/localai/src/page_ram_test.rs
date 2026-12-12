//! The memory a model needs: the measured peak plus 10 percent, rounded up to 100 MB, said on the page, and a warning (never a hidden
//! row) where less is free.

use crate::{
    catalog::{CATALOG, KEV_0_6B, KEV_0_6B_GGUF, QWEN3_0_6B, QWEN3_1_7B, QWEN3_4B},
    limits::{ram_short, PHONE_MODEL_BUDGET_MB},
    page::{keys, ram_text, rows, Button, Row},
    store::ModelStore,
    testdir::TestDir,
};

fn row<'a>(list: &'a [Row], id: &str) -> &'a Row {
    list.iter().find(|r| r.model_id == id).expect("the model is on the page")
}

/// The rule of the catalog, in whole megabytes: the peak, plus a tenth, up to the next 100.
fn rule(peak_mb: u32) -> u32 {
    (peak_mb * 11).div_ceil(10).div_ceil(100) * 100
}

#[test]
fn the_ram_of_a_model_is_its_measured_peak_plus_ten_percent_rounded_up_to_100_mb() {
    // The peaks: onnxruntime on Kev at 499 tokens; the candle runtime on the writers at a prompt of 3,000 tokens, the size of a chunk of
    // 1,800 words; Kev on candle at about 500 tokens (849 MB measured at 205 tokens, plus 75 MB carried over from the 0.6B writer).
    for (spec, peak) in [(&KEV_0_6B, 559), (&KEV_0_6B_GGUF, 924), (&QWEN3_0_6B, 1_580), (&QWEN3_1_7B, 3_059), (&QWEN3_4B, 6_484)] {
        assert_eq!(spec.ram_mb, rule(peak), "{}", spec.id);
    }
    assert_eq!(
        [KEV_0_6B.ram_mb, KEV_0_6B_GGUF.ram_mb, QWEN3_0_6B.ram_mb, QWEN3_1_7B.ram_mb, QWEN3_4B.ram_mb],
        [700, 1_100, 1_800, 3_400, 7_200]
    );
}

#[test]
fn a_row_says_how_much_free_memory_the_model_needs_in_gigabytes() {
    for (mb, number) in [(700, "0.7"), (1_100, "1.1"), (1_800, "1.8"), (3_400, "3.4"), (7_200, "7.2"), (7_201, "7.3")] {
        let size = ram_text(mb);
        assert_eq!((size.number.as_str(), size.unit_key), (number, "ai-unit-gb"), "{mb} MB");
    }
    let dir = TestDir::new("page-ram-text");
    let list = rows(&ModelStore::at(dir.path()), &[], None);
    for spec in CATALOG {
        assert_eq!(row(&list, spec.id).ram_size, ram_text(spec.ram_mb), "{}", spec.id);
    }
    assert!(keys().contains(&"ai-ram-needs"));
}

#[test]
fn less_free_memory_than_the_model_needs_is_a_note_and_exactly_enough_is_not() {
    assert_eq!(ram_short(1_800, 1_799).map(|n| (n.key, n.asked, n.used)), Some(("ai-limit-ram", 1_800, 1_799)));
    assert_eq!(ram_short(1_800, 1_800), None, "nothing is kept back: the margin is in the number");
    assert_eq!(ram_short(7_200, 0).map(|n| n.used), Some(0));
}

#[test]
fn a_model_that_needs_more_than_is_free_stays_on_the_page_with_a_warning_and_all_its_buttons() {
    let dir = TestDir::new("page-ram-warn");
    let store = ModelStore::at(dir.path());
    let few = rows(&store, &[], Some(3_000));
    assert_eq!(few.len(), CATALOG.len(), "no row is hidden");
    for id in ["qwen3-1.7b", "qwen3-4b"] {
        let r = row(&few, id);
        let note = r.too_big.expect("a warning");
        assert_eq!((note.key, note.used), ("ai-limit-ram", 3_000), "{id}");
        assert_eq!(r.buttons, vec![Button::Download], "{id} can still be downloaded");
    }
    assert!(row(&few, "qwen3-0.6b").too_big.is_none());
    assert!(row(&few, "kev-0.6b").too_big.is_none());
    // Enough memory, or no figure from the device: no warning.
    assert!(rows(&store, &[], Some(7_200)).iter().all(|r| r.too_big.is_none()));
    assert!(rows(&store, &[], None).iter().all(|r| r.too_big.is_none()));
    // A device with almost nothing free: every row warns and every row stays.
    let none = rows(&store, &[], Some(0));
    assert!(none.iter().all(|r| r.too_big.is_some()) && none.len() == CATALOG.len());
}

#[test]
fn a_phone_budget_warns_for_the_two_larger_writers_only() {
    let dir = TestDir::new("page-ram-phone");
    let phone = rows(&ModelStore::at(dir.path()), &[], Some(PHONE_MODEL_BUDGET_MB));
    assert!(row(&phone, "qwen3-4b").too_big.is_some());
    assert!(row(&phone, "qwen3-1.7b").too_big.is_some());
    assert!(row(&phone, "qwen3-0.6b").too_big.is_none());
    assert!(row(&phone, "kev-0.6b").too_big.is_none());
}
