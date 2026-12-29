use super::*;

fn pack(upload: u8) -> Mark {
    Mark::Pack {
        hash: PackName::from_bytes([0xAB; 32]),
        upload: UploadId::from_bytes([upload; 16]),
    }
}

fn head(number: u64) -> Mark {
    Mark::Head {
        number: HeadNumber::new(number).unwrap(),
        hash: HeadHash::from_bytes([0xCD; 48]),
    }
}

#[test]
fn a_mark_is_read_as_it_was_written() {
    for mark in [pack(1), head(1), head(u64::MAX)] {
        assert_eq!(Mark::parse(&mark.to_string()), Some(mark));
    }
    assert_eq!(
        pack(1).to_string(),
        format!("pack-{}-{}", "ab".repeat(32), "01".repeat(16))
    );
    assert_eq!(head(7).to_string(), format!("head-7-{}", "cd".repeat(48)));
}

/// The same bytes sent twice are two versions, and so are two heads with one hash. RED without the upload or
/// the number in the text: "replace version 7" would then also replace version 8.
#[test]
fn two_versions_never_have_one_mark() {
    assert_ne!(pack(1).to_string(), pack(2).to_string());
    assert_ne!(head(1).to_string(), head(2).to_string());
}

/// Anything else is no mark: what the old door wrote, a second spelling of the same, a part of one.
#[test]
fn nothing_else_is_a_mark() {
    let pack = pack(1).to_string();
    let head = head(7).to_string();
    for text in [
        String::new(),
        "*".to_string(),
        // the MD5 of an upload in one piece, and of one in parts
        "d41d8cd98f00b204e9800998ecf8427e".to_string(),
        "d41d8cd98f00b204e9800998ecf8427e-3".to_string(),
        pack.to_uppercase(),
        format!("\"{pack}\""),
        format!("{pack}-"),
        format!("{pack}-00"),
        pack[..pack.len() - 2].to_string(),
        pack.replace("pack", "head"),
        head.replace("head-7", "head-07"),
        head.replace("head-7", "head-+7"),
        head.replace("head-7", "head-0"),
        head.replace("head", "pack"),
    ] {
        assert_eq!(Mark::parse(&text), None, "`{text}`");
    }
}
