use super::*;
use crate::{exe_ask::{Cpu, Os}, scratch::Scratch};

fn store(name: &str) -> Scratch {
    let path = std::env::temp_dir().join(format!("azci-exe-box-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

fn question(kind: Kind) -> String {
    Ask { kind, program: "x".to_string(), words: Vec::new(), variables: Vec::new(), abilities: Vec::new(), seconds: 5 }.to_command()
}

#[test]
fn only_an_end_with_0_passes() {
    let of = |ended: Ended| {
        let mut state = State::new(Status::Running);
        settle(&mut state, &ended);
        (state.status, state.exit)
    };
    assert_eq!(of(Ended::Code(0)), (Status::Passed, Some(0)));
    // 256 is 0 for a program that looks at eight bits only
    for code in [1, 3, 256, -1_073_741_819] {
        assert_eq!(of(Ended::Code(code)), (Status::Failed, Some(code)));
    }
    assert_eq!(of(Ended::Signal(9)), (Status::Failed, Some(137)));
    assert_eq!(of(Ended::Cancelled), (Status::Cancelled, None));
    assert_eq!(of(Ended::Stopped(String::new())), (Status::Failed, Some(124)));
    assert_eq!(of(Ended::NotStarted(String::new())), (Status::Failed, Some(127)));
}

#[test]
fn the_list_is_asked_first_and_then_the_program() {
    let root = store("order");
    let here = Kind::here().unwrap();
    let other = Kind { cpu: if here.cpu == Cpu::X86_64 { Cpu::Arm64 } else { Cpu::X86_64 }, ..here };
    // a sender who is not on the list hears only that, not which system the machine has and not whether the question was a good one
    assert_eq!(takes(&root, "aa", "@azci-exe nonsense"), Err(No::Off));
    exe_list::add(&root, exe_list::Allowed { id: "aa".to_string(), name: "mac".to_string() }).unwrap();
    assert_eq!(takes(&root, "bb", &question(other)), Err(No::Sender));
    if walls().is_err() {
        assert!(matches!(takes(&root, "aa", &question(here)), Err(No::NoWalls(_))));
        return;
    }
    assert_eq!(takes(&root, "aa", &question(other)), Err(No::Wrong { program: other, machine: here }));
    let windows = Kind { os: Os::Windows, ..here };
    if here.os != Os::Windows {
        assert_eq!(takes(&root, "aa", &question(windows)), Err(No::Wrong { program: windows, machine: here }));
    }
    assert!(matches!(takes(&root, "aa", "@azci-exe nonsense"), Err(No::Question(_))));
    assert!(takes(&root, "aa", &question(here)).is_ok());
}

#[test]
fn a_pong_says_for_the_one_that_asks_whether_its_programs_run() {
    let root = store("pong");
    let store = Store { root: root.to_path_buf() };
    let of = |sender: &str| pong_part(Some(&store), sender);
    assert_eq!(No::from_json(&of("aa")["refuses"]), No::Off);
    exe_list::add(&root, exe_list::Allowed { id: "aa".to_string(), name: "mac".to_string() }).unwrap();
    assert_eq!(No::from_json(&of("bb")["refuses"]), No::Sender);
    assert_eq!(of("aa")["refuses"].is_null(), walls().is_ok());
    assert_eq!(Kind::named(of("aa")["os"].as_str().unwrap(), of("aa")["arch"].as_str().unwrap()), Kind::here());
    assert_eq!(No::from_json(&pong_part(None, "aa")["refuses"]), No::Off);
}

#[test]
fn a_crash_on_windows_is_said_in_words_and_an_exit_code_is_not() {
    assert_eq!(crash(0xC000_0005_u32.cast_signed()).as_deref(), Some("Windows ended the program: it used memory that is not its own (0xC0000005)"));
    assert!(crash(0xC000_0135_u32.cast_signed()).is_some_and(|said| said.contains("--with")));
    assert!(crash(0xC123_4567_u32.cast_signed()).is_some_and(|said| said.contains("0xC1234567")));
    for code in [0, 1, 7, 124, 255, i32::MAX] {
        assert_eq!(crash(code), None);
    }
}
