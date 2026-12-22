use std::path::Path;

use azul_appkit::l10n_check::{check, ftl_ids};

use super::*;

#[test]
fn every_word_is_there_in_english_and_german() {
    let problems = check(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &["azimport"], EN, DE);
    assert!(problems.is_empty(), "{problems:#?}");
    assert_eq!(ftl_ids(EN).unwrap(), ftl_ids(DE).unwrap());
}
