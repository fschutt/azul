use azlin_seams::Hash32;

use super::{choose, Choice, Side, Word};

/// Two devices that know the same two histories, each the other one as its own, come to the same: else they would write over each other's files for
/// ever.
#[test]
fn whoever_chooses_between_two_histories_chooses_the_same() {
    let word = |n: usize| Word { weight: (n / 2) as u8, is_out: n % 2 == 1 };
    // None, one or two words of each history.
    let mut all = vec![Vec::new()];
    for a in 0..6 {
        all.push(vec![word(a)]);
        all.extend((0..6).map(|b| vec![word(a), word(b)]));
    }
    let side = |words: &Vec<Word>, bits: usize, hash: u8| Side { words: words.clone(), key: (bits >> 2) as u32, has_first: bits & 1 == 1, grade: (bits & 2) as u8, hash: Hash32::from_bytes([hash; 32]) };
    for mine in all.iter().filter(|words| !words.is_empty()) {
        for theirs in all.iter().filter(|words| !words.is_empty()) {
            for bits in 0..64 {
                let (mine, theirs) = (side(mine, bits & 7, 1), side(theirs, bits >> 3, 2));
                let mirrored = match choose(&theirs, &mine) {
                    Choice::Mine => Choice::Theirs,
                    Choice::Theirs => Choice::Mine,
                    Choice::Open => Choice::Open,
                };
                assert_eq!(choose(&mine, &theirs), mirrored, "{mine:?} {theirs:?}");
            }
        }
        // One in which nothing holds is damage.
        assert_eq!(choose(&side(mine, 0, 1), &side(&Vec::new(), 3, 0)), Choice::Mine);
    }
    // Whoever is out never wins against whoever put him out, with the help of nobody lighter.
    let (owner, out, friend) = (Word { weight: 2, is_out: false }, Word { weight: 2, is_out: true }, Word { weight: 1, is_out: false });
    assert_eq!(choose(&side(&vec![owner], 0, 2), &side(&vec![out, friend], 3, 1)), Choice::Mine);
    // Two owners who put each other out: nobody can tell.
    assert_eq!(choose(&side(&vec![out], 3, 1), &side(&vec![out, friend], 3, 2)), Choice::Open);
}
