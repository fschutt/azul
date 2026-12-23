//! The desktop's "save as" after the person chose a place: the write is the answer.

use super::*;

#[test]
fn a_write_that_fails_is_a_failure_with_its_reason_and_not_a_cancel() {
    let folder = std::env::temp_dir().join(format!("azul-export-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let place = folder.join("report.pdf");
    let saved = written_export(place.to_str().unwrap(), b"%PDF");
    assert_eq!(saved, ExportResult::new(OptionString::Some(AzString::from("report.pdf"))));
    assert_eq!(std::fs::read(&place).unwrap(), b"%PDF");
    std::fs::remove_file(&place).unwrap();
    std::fs::remove_dir(&folder).unwrap();

    // the folder is gone when the bytes are to be written
    let failed = written_export(place.to_str().unwrap(), b"%PDF");
    assert!(failed.saved_as.is_none());
    assert!(failed.error.into_option().is_some_and(|why| !why.as_str().is_empty()), "the reason is told");
}
