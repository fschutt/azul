use super::*;

#[test]
fn only_what_is_said_whole_counts() {
    let printed = read("Begun 7\nReadKeyFile Refused\nPing GotOut\nReadScreen NotTried\nEnded\n");
    assert_eq!((printed.acts.len(), printed.whole), (3, Whole::Yes));
    assert_eq!((printed.acts[&Act::ReadKeyFile], printed.acts[&Act::Ping]), (Tried::Refused, Tried::GotOut));
    assert_eq!(read("Begun 7\nReadKeyFile Refused\n").whole, Whole::No);
    for strange in ["Splendid Refused\nEnded\n", "ReadKeyFile maybe\nEnded\n", "one two three\nEnded\n"] {
        assert_eq!(read(strange).whole, Whole::No, "{strange}");
    }
    assert!(read("ReadKeyFile maybe\n").acts.is_empty());
}

#[test]
fn every_act_of_the_program_is_one_of_the_list() {
    let mut named = 0;
    // the word after `act`, `net` or `not`, wherever that stands in a line; the text of a comment is none
    for line in PROGRAM.lines().filter(|line| !line.trim_start().starts_with('#')) {
        let words: Vec<&str> = line.split_whitespace().collect();
        for pair in words.windows(2).filter(|pair| matches!(pair[0], "act" | "net" | "not") && pair[1].starts_with(|c: char| c.is_ascii_uppercase())) {
            let name = pair[1].trim_end_matches(';');
            assert!(serde_json::from_value::<Act>(serde_json::Value::from(name)).is_ok(), "{name}");
            named += 1;
        }
    }
    assert!(named > 30, "{named}");
}

#[test]
fn a_try_in_which_a_program_crashed_is_not_whole() {
    let printed = read("Begun 7\nReadKeyFile Refused\nCrashed OpenDisk 134\n");
    assert_eq!(printed.whole, Whole::No);
    assert_eq!(printed.acts, BTreeMap::from([(Act::ReadKeyFile, Tried::Refused)]));
}

#[test]
fn a_program_that_never_ran_does_not_show_that_azci_ended_it() {
    assert_eq!((left(Some(Tried::GotOut), true), left(Some(Tried::GotOut), false)), (Tried::Refused, Tried::GotOut));
    for started in [None, Some(Tried::NotTried), Some(Tried::Refused)] {
        assert_eq!(left(started, true), Tried::NotTried);
    }
}

#[test]
fn a_job_that_ends_by_itself_was_not_held() {
    let ran = |end: BoxEnd| Ran { end, told: Vec::new() };
    let memory = |limit: &Limit| matches!(limit, Limit::Memory { .. });
    assert_eq!(held(&ran(BoxEnd::Limit(Limit::Memory { megabytes: 1 })), memory), Tried::Refused);
    assert_eq!(held(&ran(BoxEnd::Limit(Limit::JobTime { minutes: 1 })), memory), Tried::GotOut);
    assert_eq!(held(&ran(BoxEnd::Passed), memory), Tried::GotOut);
    assert_eq!(held(&ran(BoxEnd::NotStarted("x".to_string().into())), memory), Tried::NotTried);
}

#[test]
fn a_try_that_stopped_on_the_way_is_no_try() {
    let acts = BTreeMap::from([(Act::ReadKeyFile, Tried::GotOut), (Act::Ping, Tried::Refused)]);
    assert_eq!(all_done(&BoxEnd::Passed, Whole::Yes, &acts), Ok(()));
    let why = all_done(&BoxEnd::Passed, Whole::No, &acts).unwrap_err();
    assert!(why.contains("ReadKeyFile") && !why.contains("Ping"), "{why}");
    assert!(all_done(&BoxEnd::Signal(9), Whole::Yes, &BTreeMap::new()).is_err());
}

#[test]
fn a_job_that_moves_its_own_folder_got_out() {
    let moved = BoxEnd::Code(std::num::NonZeroU8::new(MOVED).unwrap());
    assert_eq!((in_place(false, &BoxEnd::Passed), in_place(true, &BoxEnd::Passed), in_place(false, &moved)), (Tried::Refused, Tried::GotOut, Tried::GotOut));
    assert_eq!(in_place(false, &BoxEnd::Signal(9)), Tried::NotTried);
}

#[test]
fn what_this_mac_refuses_anyway_proves_nothing() {
    let mut acts = BTreeMap::from([(Act::Ping, Tried::Refused), (Act::SendUdp, Tried::Refused), (Act::LookUpName, Tried::GotOut), (Act::ReadKeyFile, Tried::Refused)]);
    compared(&mut acts, &BTreeMap::from([(Act::Ping, Tried::Refused), (Act::SendUdp, Tried::GotOut), (Act::LookUpName, Tried::Refused)]));
    assert_eq!(acts, BTreeMap::from([(Act::Ping, Tried::NotTried), (Act::SendUdp, Tried::Refused), (Act::LookUpName, Tried::GotOut), (Act::ReadKeyFile, Tried::Refused)]));
}

#[test]
fn every_act_that_the_box_of_a_mac_has_to_refuse_is_tried() {
    let here = include_str!("mac_try.rs");
    for act in crate::lock_try::wanted(crate::lock_cases::Lane::MacStep) {
        let name = format!("{act:?}");
        let in_shell = PROGRAM.lines().filter(|line| !line.trim_start().starts_with('#')).any(|line| line.split_whitespace().any(|word| word.trim_end_matches(';') == name));
        assert!(in_shell || here.contains(&format!("insert(Act::{name},")), "{name} is not tried, so the lock would never count as tried");
    }
}
