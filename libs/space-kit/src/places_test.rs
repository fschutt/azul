use azlin_seams::Hash32;

use super::{choose, Choice, Heavy, Side};

/// Two devices that know the same two histories, each the other one as its own, come to the same: else they would write over each other's files for
/// ever.
#[test]
fn whoever_chooses_between_two_histories_chooses_the_same() {
    let mut sides = Vec::new();
    for heavy in [Heavy::None, Heavy::Out, Heavy::In] {
        for bits in 0..32u8 {
            let bit = |n: u8| bits >> n & 1 == 1;
            sides.push(Side { is_there: !bit(4), heavy, is_tainted: bit(0), key: u32::from(bit(1)), has_first: bit(2), grade: u8::from(bit(3)), hash: Hash32::ZERO });
        }
    }
    for mine in &sides {
        for theirs in sides.iter().filter(|theirs| theirs.is_there || mine.is_there) {
            let (mine, theirs) = (Side { hash: Hash32::from_bytes([1; 32]), ..*mine }, Side { hash: Hash32::from_bytes([2; 32]), ..*theirs });
            let mirrored = match choose(&theirs, &mine) {
                Choice::Mine => Choice::Theirs,
                Choice::Theirs => Choice::Mine,
                open => open,
            };
            assert_eq!(choose(&mine, &theirs), mirrored, "{mine:?} {theirs:?}");
        }
    }
    let side = |heavy, is_tainted| Side { is_there: true, heavy, is_tainted, key: 0, has_first: true, grade: 0, hash: Hash32::ZERO };
    // Without a word of an owner nobody writes the list anew, whatever speaks for it.
    let strong = Side { key: 9, grade: 9, ..side(Heavy::None, false) };
    assert_eq!(choose(&side(Heavy::None, false), &strong), Choice::Open { settles: true });
    assert_eq!(choose(&side(Heavy::In, true), &strong), Choice::Mine);
    // An honest owner who builds on what somebody wrote who is out does not make it right.
    assert_eq!(choose(&side(Heavy::In, false), &Side { key: 9, grade: 9, ..side(Heavy::In, true) }), Choice::Mine);
    assert_eq!(choose(&side(Heavy::Out, false), &side(Heavy::Out, false)), Choice::Open { settles: false });
}
