use super::*;

/// Asks `memo` for the thing of page `n`, which has `bytes` bytes; whether it had to be made.
fn made_again(memo: &UriMemo<u32>, n: u32, bytes: usize) -> bool {
    let mut made = false;
    let got = memo.get_or_make(&format!("data:x;name={n};base64,AA=="), |_| {
        made = true;
        Some((n, bytes))
    });
    assert_eq!(got, Some(n));
    made
}

#[test]
fn what_is_kept_has_a_limit_in_bytes_not_only_in_number() {
    let memo = UriMemo::new(64, 100);
    for n in 0..10 {
        assert!(made_again(&memo, n, 40));
    }
    // two of 40 bytes fit under 100: the last two
    assert!(!made_again(&memo, 9, 40));
    assert!(!made_again(&memo, 8, 40));
    assert!(made_again(&memo, 7, 40));
}

#[test]
fn one_thing_larger_than_the_limit_is_kept_alone() {
    let memo = UriMemo::new(64, 100);
    assert!(made_again(&memo, 1, 40));
    assert!(made_again(&memo, 2, usize::MAX));
    assert!(!made_again(&memo, 2, usize::MAX));
    // the next one takes its place
    assert!(made_again(&memo, 3, 40));
    assert!(made_again(&memo, 2, usize::MAX));
}

#[test]
fn the_number_is_a_limit_as_well() {
    let memo = UriMemo::new(2, usize::MAX);
    for n in 0..3 {
        assert!(made_again(&memo, n, 1));
    }
    assert!(!made_again(&memo, 2, 1));
    assert!(!made_again(&memo, 1, 1));
    assert!(made_again(&memo, 0, 1));
}
