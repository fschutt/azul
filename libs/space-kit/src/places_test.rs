use azlin_seams::Hash32;
use azul_storage::{testing::TempDir, Drive};

use super::{choose, put_back, weigh, Act, Choice, Heavy, Kept, Settles, Side, Weighed};
use crate::ServiceFolder;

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

/// Whoever relies on a copy, or on what was put back, hears when it is not there.
#[test]
fn a_copy_that_cannot_be_written_is_an_error() {
    let dir = TempDir::new("space-kit-copies");
    let kept = Kept::at(dir.path().join("kept"));
    kept.put("a/1", b"one").unwrap();
    kept.put_tag("a/1", "tag");
    kept.put("a/1", b"one").unwrap();
    assert_eq!((kept.get("a/1"), kept.tag("a/1")), (Some(b"one".to_vec()), Some(String::from("tag"))), "the same bytes again change nothing");
    kept.put("a/1", b"two").unwrap();
    assert_eq!((kept.get("a/1"), kept.tag("a/1")), (Some(b"two".to_vec()), None));
    kept.forget("a/1").unwrap();
    kept.forget("a/1").unwrap();
    // Something is in the way.
    std::fs::create_dir_all(dir.path().join("kept/b/2/x")).unwrap();
    assert!(kept.put("b/2", b"two").is_err() && kept.forget("b/2").is_err());
    // A log that is read for the first time and cannot be kept whole is one without copies.
    let first = kept.for_the_first_time();
    for key in ["b/1", "b/2", "b/3"] {
        first.put(key, b"x").unwrap();
    }
    assert!(kept.take_over(&first).is_err());
    assert_eq!(kept.get("b/1"), None);
}

#[test]
fn what_is_put_back_is_there_or_it_is_an_error() {
    let dir = TempDir::new("space-kit-put-back");
    let drive = ServiceFolder::new(dir.path());
    put_back(&drive, "a/1", b"one").unwrap();
    drive.put("a/1", b"rubbish").unwrap();
    put_back(&drive, "a/1", b"one").unwrap();
    assert_eq!(drive.get("a/1").unwrap(), b"one");
    std::fs::create_dir_all(dir.path().join("a/2/x")).unwrap();
    assert!(put_back(&drive, "a/2", b"two").is_err());
}
