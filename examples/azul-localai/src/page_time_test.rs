use crate::{
    catalog::{CATALOG, QWEN3_0_6B, QWEN3_1_7B, QWEN3_4B, KEV_0_6B},
    limits::PHONE_MODEL_BUDGET_MB,
    page::{keys, rows, time_key_of, Row},
    store::ModelStore,
    testdir::TestDir,
};

fn row<'a>(list: &'a [Row], id: &str) -> &'a Row {
    list.iter().find(|r| r.model_id == id).expect("the model is on the page")
}

#[test]
fn a_writer_has_a_time_class_and_the_classifier_has_none() {
    assert_eq!(time_key_of(&KEV_0_6B), None);
    assert_eq!(time_key_of(&QWEN3_0_6B), Some("ai-time-short"));
    assert_eq!(time_key_of(&QWEN3_1_7B), Some("ai-time-minutes"));
    assert_eq!(time_key_of(&QWEN3_4B), Some("ai-time-long"));
    let all = keys();
    for spec in CATALOG {
        if let Some(key) = time_key_of(spec) {
            assert!(all.contains(&key), "{key} is a key of the crate");
        }
    }
    assert!(all.contains(&"ai-page-time-phones"));
}

#[test]
fn every_row_carries_the_time_class_of_its_model() {
    let dir = TestDir::new("page-time");
    let list = rows(&ModelStore::at(dir.path()), &[], None);
    assert_eq!(row(&list, "kev-0.6b").time_key, None);
    assert_eq!(row(&list, "qwen3-4b").time_key, Some("ai-time-long"));
}

#[test]
fn the_large_writer_is_offered_from_about_4700_mb_free_and_not_on_a_phone() {
    let dir = TestDir::new("page-4b-ram");
    let store = ModelStore::at(dir.path());
    // A quarter of the free memory is kept for the app: 3,500 MB asks for 4,667 free.
    assert!(row(&rows(&store, &[], Some(4_700)), "qwen3-4b").too_big.is_none());
    assert!(row(&rows(&store, &[], Some(4_600)), "qwen3-4b").too_big.is_some());
    assert!(row(&rows(&store, &[], Some(2_400)), "qwen3-1.7b").too_big.is_none());
    let phone = rows(&store, &[], Some(PHONE_MODEL_BUDGET_MB));
    assert!(row(&phone, "qwen3-4b").too_big.is_some(), "no 4B on a phone");
    assert!(row(&phone, "qwen3-1.7b").too_big.is_none());
    assert!(row(&phone, "kev-0.6b").too_big.is_none());
}
