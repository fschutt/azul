//! Which two servers die in which step.

use std::collections::BTreeSet;

use super::*;

#[test]
fn six_steps_have_every_pair_in_both_orders() {
    let names = ["n1", "n2", "n3"].map(str::to_string);
    let pairs = (0..6).map(|step| pair(&names, step).unwrap());
    let pairs: BTreeSet<_> = pairs.collect();
    assert_eq!(pairs.len(), 6);
    assert!(pairs.iter().all(|(first, second)| first != second));
    assert!(pair(&names[..2], 0).is_err());
}
