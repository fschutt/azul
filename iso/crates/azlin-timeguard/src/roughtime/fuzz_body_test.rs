//! The fuzz body itself, on a good answer to another question that is changed in many ways.

use super::*;
use crate::roughtime::testing::{question, Answer};
use crate::testing::Dice;

#[test]
fn no_changed_answer_passes() {
    let good = Answer::to(1, &question(1, 7)).packet();
    assert_eq!(fuzz_one(&good), Fuzzed::Refused);
    assert_eq!(fuzz_one(&[]), Fuzzed::Refused);
    let mut dice = Dice::new(5);
    for _ in 0..2_000 {
        let mut bytes = good.clone();
        for _ in 0..=dice.below(8) {
            let at = dice.below(bytes.len() as u64) as usize;
            bytes[at] = dice.next() as u8;
        }
        bytes.truncate(1 + dice.below(bytes.len() as u64) as usize);
        assert_eq!(fuzz_one(&bytes), Fuzzed::Refused);
        // The part after the frame, as a message.
        assert_eq!(
            fuzz_one(bytes.get(12..).unwrap_or_default()),
            Fuzzed::Refused
        );
    }
}
