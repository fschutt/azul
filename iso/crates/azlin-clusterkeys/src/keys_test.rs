use super::*;

/// The rule behind the kit: a key whose loss is final lies in the kit or in shares. A new kind of key that is final and has no second
/// copy turns this red.
#[test]
fn a_key_that_nobody_can_replace_has_a_second_copy() {
    for key in ClusterKey::ALL {
        match (key.loss(), key.second_copy()) {
            (Loss::Final, SecondCopy::Replaced(how)) => {
                panic!("{key:?}: its loss is final, and its only copy is said to be {how}")
            }
            (Loss::Final, SecondCopy::Kit(_) | SecondCopy::Shares) | (Loss::Renewable, _) => {}
        }
    }
}

/// Each part of the kit that the list of keys names is a part that holds a secret.
#[test]
fn the_kit_has_a_secret_part_for_each_key_that_it_keeps() {
    let mut kept = Vec::new();
    for key in ClusterKey::ALL {
        if let SecondCopy::Kit(part) = key.second_copy() {
            assert!(!kept.contains(&part), "{part:?} is said to hold two keys");
            kept.push(part);
        }
    }
    kept.sort();
    assert_eq!(
        kept,
        [
            Part::Root,
            Part::NextMapKey,
            Part::Approver,
            Part::CopyPassword,
            Part::CopySeal,
            Part::Export
        ]
    );
}
