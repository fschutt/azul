use super::*;

fn mark(holds: Holds, byte: u8) -> Mark {
    Mark {
        holds,
        hash: PackName::from_bytes([byte; 32]),
    }
}

#[test]
fn a_mark_is_read_as_it_was_written() {
    for holds in [Holds::Files, Holds::Records] {
        let mark = mark(holds, 0xAB);
        assert_eq!(Mark::parse(&mark.to_string()), Some(mark));
    }
    let hash = "ab".repeat(32);
    let text = |holds| mark(holds, 0xAB).to_string();
    assert_eq!(text(Holds::Files), format!("pack-{hash}"));
    assert_eq!(text(Holds::Records), format!("records-{hash}"));
}

/// The pack with the messages of a conversation has the name of a pack, and only its mark says what it is. RED when both have
/// one mark: "which packs of files are there" then answers with messages, and a program that clears away what it does not
/// know deletes them.
#[test]
fn records_and_files_with_the_same_bytes_have_two_marks() {
    let (files, records) = (mark(Holds::Files, 1), mark(Holds::Records, 1));
    assert_ne!(files.to_string(), records.to_string());
    for (class, holds) in [
        (ObjectClass::Pack, Holds::Files),
        (ObjectClass::Repository, Holds::Files),
        (ObjectClass::Drop, Holds::Files),
        (ObjectClass::Records, Holds::Records),
    ] {
        assert_eq!(Holds::of(class), holds, "{class:?}");
    }
}

/// Anything else is no mark: what the old door wrote, a second spelling of the same, a part of one.
#[test]
fn nothing_else_is_a_mark() {
    let pack = mark(Holds::Files, 0xAB).to_string();
    for text in [
        String::new(),
        "*".to_string(),
        "pack-".to_string(),
        // the MD5 of an upload in one piece, and of one in parts
        "d41d8cd98f00b204e9800998ecf8427e".to_string(),
        "d41d8cd98f00b204e9800998ecf8427e-3".to_string(),
        pack.to_uppercase(),
        format!("\"{pack}\""),
        format!("{pack}-"),
        format!("{pack}-00"),
        format!("{pack}00"),
        pack[..pack.len() - 2].to_string(),
        pack.replace("pack", "Pack"),
        pack.replace("pack", "head"),
        pack.replace("pack-", "pack-0x"),
    ] {
        assert_eq!(Mark::parse(&text), None, "`{text}`");
    }
}
