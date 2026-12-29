use super::*;

#[test]
fn each_one_has_a_number_of_his_own() {
    let counts = Counts::new(2);
    let first = counts.one_more(&"a").unwrap();
    let _second = counts.one_more(&"a").unwrap();
    assert!(counts.one_more(&"a").is_none());
    let _other = counts.one_more(&"b").expect("a has nothing to do with b");
    drop(first);
    assert!(counts.one_more(&"a").is_some());
}

/// Otherwise every device that was ever here would stay in memory.
#[test]
fn whoever_has_none_is_forgotten() {
    let counts = Counts::new(2);
    let one = counts.one_more(&"a").unwrap();
    let two = counts.one_more(&"a").unwrap();
    drop(one);
    assert_eq!(held(&counts.now).len(), 1);
    drop(two);
    assert!(held(&counts.now).is_empty());
}
