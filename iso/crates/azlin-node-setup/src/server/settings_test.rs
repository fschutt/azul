use super::*;

#[test]
fn a_file_is_cut_as_it_lies_on_the_disk() {
    let cut = cut(&[(512, 3), (9, 2)], b"abcde");
    let cut: Vec<(u64, &[u8])> = cut.iter().map(|(at, bytes)| (*at, &bytes[..])).collect();
    assert_eq!(cut, [(512, &b"abc"[..]), (9, &b"de"[..])]);
}
