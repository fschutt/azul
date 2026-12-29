//! What the person is told after an export was offered to the share sheet, and which files an open request brings in.

use azul::{
    dialog::{ExportResult, OpenAction, OpenedItem, OpenedKind},
    option::{OptionString, OptionU64},
    vec::OpenedItemVec,
};

use super::*;

fn item(name: &str, kind: OpenedKind, path: Option<&str>, error: Option<&str>) -> OpenedItem {
    OpenedItem {
        name: name.into(),
        mime: "".into(),
        uri: "".into(),
        text: "".into(),
        path: path.map_or(OptionString::None, |p| OptionString::Some(p.into())),
        error: error.map_or(OptionString::None, |e| OptionString::Some(e.into())),
        size: OptionU64::None,
        kind,
        writable: false,
    }
}

fn request(items: Vec<OpenedItem>) -> OpenRequest {
    OpenRequest { action: OpenAction::View, items: OpenedItemVec::from_vec(items), launched_app: false, skipped: 0 }
}

#[test]
fn an_export_is_said_where_it_is_and_a_share_that_failed_says_why() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let said = share_notice("/data/exports/report.pdf", None);
    assert!(said.contains("/data/exports/report.pdf"), "{said}");
    // the sheet showing, and a platform without one, leave the sentence of an export
    assert_eq!(share_notice("/p/a.pdf", Some(&ShareStatus::Shown)), share_notice("/p/a.pdf", None));
    assert_eq!(share_notice("/p/a.pdf", Some(&ShareStatus::Unsupported("a desktop".into()))), share_notice("/p/a.pdf", None));
    let failed = share_notice("/p/a.pdf", Some(&ShareStatus::Failed("no app takes it".into())));
    assert!(failed.contains("/p/a.pdf") && failed.contains("no app takes it"), "{failed}");
    let refused = share_notice("/p/a.pdf", Some(&ShareStatus::Refused("too many items".into())));
    assert!(refused.contains("too many items"), "{refused}");
}

#[test]
fn the_files_of_a_request_come_in_order_and_a_link_or_a_text_is_no_file() {
    let arrived = arrived_files(&request(vec![
        item("a.md", OpenedKind::File, Some("/inbox/1/a.md"), None),
        item("https://example.org", OpenedKind::Url, None, None),
        item("b.docx", OpenedKind::File, Some("/inbox/2/b.docx"), None),
        item("note", OpenedKind::Text, None, None),
    ]));
    assert_eq!(
        arrived,
        vec![
            Arrived::File { name: "a.md".into(), path: PathBuf::from("/inbox/1/a.md") },
            Arrived::File { name: "b.docx".into(), path: PathBuf::from("/inbox/2/b.docx") },
        ]
    );
}

#[test]
fn a_file_that_did_not_arrive_says_its_name_and_why() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let arrived = arrived_files(&request(vec![item("big.xlsx", OpenedKind::File, None, Some("larger than 256 MiB"))]));
    match arrived.as_slice() {
        [Arrived::Failed { sentence }] => {
            assert!(sentence.contains("big.xlsx") && sentence.contains("larger than 256 MiB"), "{sentence}");
        }
        other => panic!("one failure expected: {other:?}"),
    }
}

#[test]
fn a_request_with_nothing_in_it_brings_no_file() {
    assert!(arrived_files(&request(Vec::new())).is_empty());
}

#[test]
fn a_cancel_and_a_copy_that_was_not_written_are_two_answers() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let answer = |saved_as: Option<&str>, error: Option<&str>| {
        let text = |t: Option<&str>| t.map_or(OptionString::None, |t| OptionString::Some(t.into()));
        copy_answer(RefAny::new(ExportResult { saved_as: text(saved_as), error: text(error) }))
    };
    assert_eq!(answer(Some("a.pdf"), None), CopyAnswer::Saved("a.pdf".into()));
    assert_eq!(answer(None, None), CopyAnswer::Cancelled);
    assert_eq!(answer(None, Some("the disk is full")), CopyAnswer::Failed("the disk is full".into()));

    assert_eq!(answer(None, None).sentence(), None, "a cancel says nothing");
    assert!(answer(Some("a.pdf"), None).sentence().is_some_and(|said| said.contains("a.pdf")));
    assert!(answer(None, Some("the disk is full")).sentence().is_some_and(|said| said.contains("the disk is full")));
    // something else than the dialog's answer is no cancel
    assert!(matches!(copy_answer(RefAny::new(1_u8)), CopyAnswer::Failed(_)));
}

#[test]
fn an_attachment_that_is_a_program_is_saved_with_the_mark() {
    let folder = azul_storage::testing::TempDir::new("kit-received");
    let name = FileName::whole("invoice.pdf.exe", "file");
    let writing = |place: PathBuf| Writing { place, program: "AzMail", bytes: b"MZ".to_vec() };
    let place = folder.path().join(&name);
    assert_eq!(write_marked(&writing(place.clone())), ReceivedAnswer::Copy(CopyAnswer::Saved("invoice.pdf.exe".into())));
    assert_eq!(quarantine::is_marked(&place), quarantine::supported());
    assert!(matches!(write_marked(&writing(folder.path().join("gone").join(&name))), ReceivedAnswer::Copy(CopyAnswer::Failed(_))));
}

#[test]
fn a_disk_without_the_mark_is_said_to_the_person() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let (marked, unmarked) = (ReceivedAnswer::Copy(CopyAnswer::Saved("a.exe".into())), ReceivedAnswer::SavedWithoutMark("a.exe".into()));
    assert!(unmarked.sentence().is_some_and(|said| said.contains("a.exe")));
    assert_ne!(marked.sentence(), unmarked.sentence());
    assert_eq!(ReceivedAnswer::Copy(CopyAnswer::Cancelled).sentence(), None, "a cancel says nothing");
}
