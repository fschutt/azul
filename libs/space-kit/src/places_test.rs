use azlin_seams::Hash32;

use super::{choose, weigh, Act, Choice, Heavy, Settles, Side, Weighed};

/// Two devices that know the same two histories, each the other one as its own, come to the same: else they would write over each other's files for
/// ever.
#[test]
fn whoever_chooses_between_two_histories_chooses_the_same() {
    let mut sides = Vec::new();
    for heavy in [Heavy::None, Heavy::Out, Heavy::In] {
        for bits in 0..128u8 {
            let bit = |n: u8| bits >> n & 1 == 1;
            let said = Weighed { heavy, is_highest: bit(5), is_tainted: bit(0), is_disputed: bit(6) };
            sides.push(Side { is_there: !bit(4), said, disputed: Settles::Highest, key: u32::from(bit(1)), has_first: bit(2), grade: u8::from(bit(3)), hash: Hash32::ZERO });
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
    let side = |heavy, is_tainted| Side { is_there: true, said: Weighed { heavy, is_tainted, ..Weighed::default() }, disputed: Settles::Nobody, key: 0, has_first: true, grade: 0, hash: Hash32::ZERO };
    // Without a word of an owner nobody writes the list anew, whatever speaks for it.
    let strong = Side { key: 9, grade: 9, ..side(Heavy::None, false) };
    assert_eq!(choose(&side(Heavy::None, false), &strong), Choice::Open(Settles::Heaviest));
    assert_eq!(choose(&side(Heavy::In, true), &strong), Choice::Mine);
    // An honest owner who builds on what somebody wrote who is out does not make it right.
    assert_eq!(choose(&side(Heavy::In, false), &Side { key: 9, grade: 9, ..side(Heavy::In, true) }), Choice::Mine);
    assert_eq!(choose(&side(Heavy::Out, false), &side(Heavy::Out, false)), Choice::Open(Settles::Nobody));
}

fn act(by: &str, takes: &str) -> Act {
    let some = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
    Act { by: vec![by.to_string()], is_heavy: true, takes: some(takes), ..Act::default() }
}

/// Two owners have put each other out, and a third one who saw only one of the two histories went on with it: his word does not decide it.
#[test]
fn a_third_one_does_not_decide_between_two_who_have_put_each_other_out() {
    let one = [Act { is_out: true, ..act("owner", "ben") }];
    let other = [Act { is_out: true, ..act("ben", "owner") }, act("anna", "")];
    assert!(weigh(&one, &other).is_disputed || weigh(&other, &one).is_disputed);
    // Also when Ben has a friend do it whom he made an owner.
    let gives = Act { gives: Some("friend".into()), is_out: true, ..act("ben", "") };
    let friend = [gives, Act { is_heavy: false, ..act("friend", "owner") }, act("anna", "")];
    assert!(weigh(&one, &friend).is_disputed);
    // Whoever is out for good puts nobody out.
    let ben = [Act { is_out: true, ..act("ben", "anna") }];
    let two = [act("owner", "ben"), Act { is_out: true, ..act("anna", "") }];
    let (mine, theirs) = (weigh(&two, &ben), weigh(&ben, &two));
    assert!(!mine.is_disputed && !theirs.is_disputed && mine.heavy == Heavy::In && theirs.heavy == Heavy::Out, "{mine:?} {theirs:?}");
    assert!(theirs.is_tainted && !mine.is_tainted);
}
