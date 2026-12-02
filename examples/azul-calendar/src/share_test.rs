use super::*;

#[test]
fn a_file_is_too_large_only_past_the_limit() {
    assert!(!too_large(0));
    assert!(!too_large(MAX_IMPORT_BYTES));
    assert!(too_large(MAX_IMPORT_BYTES + 1));
    // a 3 MiB file (the engine's open-with copy handles that size) is read
    assert!(!too_large(3 * 1024 * 1024));
}

#[test]
fn the_limit_is_said_in_whole_mebibytes() {
    assert_eq!(max_import_mib(), 8);
}

#[test]
fn an_import_keeps_the_events_up_to_the_limit_and_counts_the_rest() {
    assert_eq!(events_kept(0), (0, 0));
    assert_eq!(events_kept(12), (12, 0));
    assert_eq!(events_kept(MAX_IMPORT_EVENTS), (MAX_IMPORT_EVENTS, 0));
    assert_eq!(events_kept(MAX_IMPORT_EVENTS + 7), (MAX_IMPORT_EVENTS, 7));
    assert_eq!(events_kept(usize::MAX), (MAX_IMPORT_EVENTS, usize::MAX - MAX_IMPORT_EVENTS));
}

#[test]
fn the_receiver_of_an_export_or_a_printout_is_told_its_type() {
    assert_eq!(mime_of(Path::new("/data/exports/Work.ics")), Some("text/calendar"));
    assert_eq!(mime_of(Path::new("Work.ICS")), Some("text/calendar"), "any case");
    assert_eq!(mime_of(Path::new("/data/exports/Weekly Agenda.pdf")), Some("application/pdf"));
    assert_eq!(mime_of(Path::new("/data/exports/notes.txt")), None, "another extension is typed by the engine");
    assert_eq!(mime_of(Path::new("/data/exports/no-extension")), None);
}

#[test]
fn the_notices_of_a_refused_and_a_capped_import_exist_in_both_languages() {
    for key in [
        "azcalendar-import-too-big",
        "azcalendar-import-capped",
        "azcalendar-open-capped",
        "azcalendar-open-failed",
        "azcalendar-share-failed",
    ] {
        for language in ["en", "de"] {
            let ftl = std::fs::read_to_string(format!("{}/resources/{language}.ftl", env!("CARGO_MANIFEST_DIR"))).unwrap();
            assert!(ftl.lines().any(|line| line.starts_with(&format!("{key} ="))), "{key} is missing in {language}.ftl");
        }
    }
}
