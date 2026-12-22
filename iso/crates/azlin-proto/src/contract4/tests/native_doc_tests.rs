//! `iso/docs/NATIVE-PROTOCOL.md` is current (build unit S5: "`docs/NATIVE-PROTOCOL.md` from section 2.5"): the
//! test regenerates it from the tables and fails when the file differs. `AZ_BLESS=1` writes it.

use crate::contract4::harness::blessing;
use crate::contract4::native_doc::{render, PATH};

fn path() -> std::path::PathBuf {
    crate::pins::gate::repo().join(PATH)
}

#[test]
fn native_protocol_md_is_the_view_of_the_contract_the_tables_render() {
    let text = render();
    if blessing() {
        std::fs::write(path(), &text).unwrap_or_else(|e| panic!("{}: {e}", path().display()));
        return;
    }
    let on_disk = std::fs::read_to_string(path())
        .unwrap_or_else(|e| panic!("{}: {e} (AZ_BLESS=1 writes it)", path().display()));
    if on_disk != text {
        let line = on_disk
            .lines()
            .zip(text.lines())
            .position(|(a, b)| a != b)
            .map_or_else(|| "the length".to_string(), |i| format!("line {}", i + 1));
        panic!("{PATH} is not what the tables render (first difference: {line}): AZ_BLESS=1 cargo test -p azlin-proto native_protocol writes it");
    }
}

#[test]
fn the_document_names_every_verb_and_status_and_limit_and_says_it_is_generated() {
    let text = render();
    for v in azlin_contract::native::Verb::ALL {
        assert!(text.contains(&format!("`{}`", v.name())), "{}", v.name());
    }
    for s in azlin_contract::native::Status::ALL {
        assert!(text.contains(&format!("`{}`", s.name())), "{}", s.name());
    }
    for l in azlin_contract::native::LimitId::ALL {
        assert!(text.contains(l.doc_label()), "{}", l.doc_label());
    }
    assert!(text.contains("do not edit it by hand"));
    assert!(text.ends_with('\n'));
}

/// The golden frames of the document are the plan's layout assembled by hand, not whatever `join` makes.
#[test]
fn the_golden_frames_are_the_plans_layout_written_out_by_hand() {
    let by_hand = [
        // u16 verb 0x0001 | u16 flags 0 | u32 header length 1 | header a0
        "0001000000000001a0",
        // verb 0x0101 | flags 0x0001 | header length 4 | header a1 02 61 78 | body "ab"
        "0101000100000004a10261786162",
        // verb 0x0102 | flags 0x0003 | header length 1 | header a0 | body "x"
        "0102000300000001a078",
        // u16 status 1 | u32 header length 1 | header a0 | body "z"
        "000100000001a07a",
    ];
    let frames = crate::contract4::native_doc::golden_frames();
    assert_eq!(frames.len(), by_hand.len());
    let doc = render();
    for ((what, bytes), want) in frames.iter().zip(by_hand) {
        assert_eq!(bytes, want, "{what}");
        assert!(
            doc.contains(&format!("`{want}`")),
            "{what}: not in the document"
        );
    }
}
