//! The file that an ISO for one server holds: what the kernel makes of it, and what somebody who has the ISO can do with it.

use super::*;
use crate::node_json::{read, Given};

/// Unpacks an archive as `init/initramfs.c` of the kernel does: name, mode and content of each entry.
fn unpacked(mut file: &[u8]) -> Vec<(String, u32, Vec<u8>)> {
    let mut all = Vec::new();
    loop {
        // between two entries, and before the first one, it passes over zeros
        let zeros = file.iter().take_while(|byte| **byte == 0).count();
        file = &file[zeros..];
        if file.is_empty() {
            return all;
        }
        assert_eq!(&file[..6], b"070701", "another form than the kernel reads");
        let number = |at: usize| {
            let digits = std::str::from_utf8(&file[6 + 8 * at..14 + 8 * at]).unwrap();
            u32::from_str_radix(digits, 16).unwrap() as usize
        };
        let (mode, length, name) = (number(1), number(6), number(11));
        let text = &file[110..110 + name];
        assert_eq!(text.last(), Some(&0));
        let text = String::from_utf8(text[..name - 1].to_vec()).unwrap();
        let from = (110 + name).next_multiple_of(4);
        let content = file[from..from + length].to_vec();
        file = &file[(from + length).next_multiple_of(4)..];
        if text == "TRAILER!!!" {
            continue;
        }
        all.push((text, mode as u32, content));
    }
}

#[test]
fn the_kernel_unpacks_the_settings_and_the_claim_for_root_alone() {
    let node = a_node('a');
    let file = to_file(&node, b"the claim").unwrap();
    assert_eq!(file.len(), LENGTH);
    let all = unpacked(&file);
    let names: Vec<(&str, u32)> = all
        .iter()
        .map(|(name, mode, _)| (name.as_str(), *mode))
        .collect();
    assert_eq!(
        names,
        [
            ("azlin-iso", 0o040_700),
            ("azlin-iso/node.json", 0o100_600),
            ("azlin-iso/claim", 0o100_600)
        ]
    );
    assert_eq!(read(&all[1].2), Ok(Given::Here(node)));
    assert_eq!(all[2].2, b"the claim");
}

/// The ISO of a release has zeros there. The kernel finds no file in them, and the server says that it has no settings.
#[test]
fn an_empty_place_unpacks_to_nothing() {
    assert_eq!(unpacked(&[0; LENGTH]), []);
}

#[test]
fn settings_that_do_not_fit_are_refused_and_not_cut() {
    let claim = vec![7; LENGTH];
    assert_eq!(to_file(&a_node('a'), &claim), Err(NoFile::TooLong));
    // the last claim that fits stands there whole
    let most = (0..LENGTH)
        .rev()
        .find(|most| to_file(&a_node('a'), &claim[..*most]).is_ok())
        .unwrap();
    let all = unpacked(&to_file(&a_node('a'), &claim[..most]).unwrap());
    assert_eq!(all[2].2.len(), most);
}

/// The key of the link and the mark on the disk come from the join code, and neither gives away the code or the other one.
#[test]
fn another_code_has_another_link_and_another_mark() {
    let (one, two) = (a_node('a').join_code, a_node('b').join_code);
    assert_eq!(link_seed(&one).0, link_seed(&one).0);
    assert_ne!(link_seed(&one).0, link_seed(&two).0);
    assert_ne!(mark_of(&one), mark_of(&two));
    assert_ne!(mark_of(&one), hex::encode(link_seed(&one).0));
    assert!(!mark_of(&one).contains(one.expose()));
}

#[test]
fn a_word_that_nobody_knows_asks_for_nothing() {
    for asks in Asks::ALL {
        assert_eq!(Asks::parse(asks.word().as_bytes()), Some(asks));
    }
    for word in [&b""[..], b"orders", b"claim\n", b"CLAIM"] {
        assert_eq!(Asks::parse(word), None);
    }
}
