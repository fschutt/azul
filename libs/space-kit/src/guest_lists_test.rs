//! What stands in for an entry, and how it is told which are shown. (What a guest really reads is tried in `documents_test`.)

use super::*;

#[test]
fn a_hidden_entry_comes_back_as_it_was_and_no_entry_is_taken_for_one() {
    let hidden = Hidden { hash: Hash48::from_bytes([7; 48]), people: 12 };
    let bytes = hidden.encode();
    assert_eq!(Hidden::decode(&bytes), Some(hidden));
    let longer = [bytes.as_slice(), b"x"].concat();
    for bad in [&bytes[1..], &bytes[..bytes.len() - 1], &longer, b"", b"{\"body\":\"\",\"sig\":\"\"}"] {
        assert_eq!(Hidden::decode(bad), None);
    }
}

#[test]
fn the_word_about_what_is_shown_comes_back_as_it_was() {
    let since = Since { edition: u64::MAX - 3, shown: BTreeSet::from([(List::People, 0), (List::People, u64::MAX), (List::Chain, 7)]) };
    let bytes = since.encode();
    assert_eq!(Since::decode(&bytes), Some(since));
    assert_eq!(Since::decode(&bytes[..bytes.len() - 1]), None);
    let mut other_list = bytes;
    other_list[8] = 3;
    assert_eq!(Since::decode(&other_list), None);
    assert_eq!(Since::decode(b"short"), None);
}
