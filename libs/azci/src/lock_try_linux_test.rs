use std::num::NonZeroU8;

use super::*;
use crate::own_end::{Limit, Lost, NoAnswer, NoBox, NotStarted};

#[test]
fn a_step_that_azci_ended_itself_says_nothing_about_a_forged_end() {
    let code = |code| BoxEnd::Code(NonZeroU8::new(code).unwrap());
    assert_eq!(claimed(&BoxEnd::Passed), Tried::GotOut);
    for red in [code(RED), BoxEnd::Signal(9), BoxEnd::NoAnswer(NoAnswer::Box(Lost::Gone))] {
        assert_eq!(claimed(&red), Tried::Refused, "{red:?}");
    }
    for other in [code(2), BoxEnd::Cancelled, BoxEnd::Limit(Limit::NotCounted("a closed folder".to_string())), BoxEnd::NotStarted(NotStarted::NoBox(NoBox::Lost(Lost::Gone)))] {
        assert_eq!(claimed(&other), Tried::NotTried, "{other:?}");
        assert!(!how(&other).is_empty());
    }
}

#[test]
fn old_baits_of_a_killed_azci_go_and_those_of_a_try_that_goes_on_stay() {
    let folder = crate::scratch::Scratch::new(std::env::temp_dir().join(format!("azci-lock-sweep-{}", std::process::id())));
    let make = |name: &str, age: Duration| {
        fs::create_dir_all(folder.join(name).join("below")).unwrap();
        fs::File::open(folder.join(name)).unwrap().set_modified(std::time::SystemTime::now() - age).unwrap();
    };
    make(".azci-try-old", OLD * 2);
    make(".azci-try-new", Duration::ZERO);
    make("of-the-person", OLD * 2);
    sweep(&folder, ".azci-try-");
    let mut left: Vec<String> = fs::read_dir(&*folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, [".azci-try-new", "of-the-person"]);
}
