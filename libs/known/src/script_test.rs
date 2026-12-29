use super::*;

#[test]
fn an_answer_without_its_end_is_not_known() {
    let answers = Answers::of("noise\nAZ-SAID a 1\nAZ-SAID a  two\nAZ-CODE a 0\nAZ-CODE empty 0\nAZ-CODE gone 44\nAZ-SAID bad half\nAZ-CODE bad 100\nAZ-SAID cut 5\n");
    assert_eq!(answers.lines("a"), Read::Known(vec!["1", " two"]));
    assert_eq!(answers.line("a"), Read::NotKnown(Why::Unreadable), "two lines are not one");
    assert_eq!(answers.lines("empty"), Read::Known(vec![]));
    assert_eq!(answers.line("empty"), Read::NotKnown(Why::Unreadable));
    assert_eq!(answers.line("gone"), Read::NotThere);
    assert_eq!(answers.number("bad"), Read::NotKnown(Why::Ended { code: 100 }));
    assert_eq!(answers.number("cut"), Read::NotKnown(Why::NoAnswer));
    assert_eq!(answers.number("never"), Read::NotKnown(Why::NoAnswer));
    assert_eq!(Answers::of("AZ-SAID ab 1\nAZ-CODE ab 0\n").line("a"), Read::NotKnown(Why::NoAnswer), "the name is whole");
}

#[test]
#[cfg(unix)]
fn a_shell_says_the_value_and_the_code_of_each_question() {
    let script = format!(
        "set -eu\n{ASK}{}",
        "two() { echo one; echo 'AZ-CODE two 1'; }\nfails() { echo part; return 7; }\nnone() { return 44; }\n\
         ask two two\nask fails fails\nask none none\nask quiet true\nask lost no-such-program-here\nask number echo 12\nask input cat\nexit 3\nask late true\n"
    );
    let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    let text = String::from_utf8(out.stdout).unwrap();
    let answers = Answers::of(&text);
    assert_eq!(answers.lines("two"), Read::Known(vec!["one", "AZ-CODE two 1"]), "a value cannot end its own question");
    assert_eq!(answers.line("fails"), Read::NotKnown(Why::Ended { code: 7 }));
    assert_eq!(answers.line("none"), Read::NotThere);
    assert_eq!(answers.lines("quiet"), Read::Known(vec![]));
    assert_eq!(answers.line("lost"), Read::NotKnown(Why::Ended { code: 127 }));
    assert_eq!(answers.number("number"), Read::Known(12));
    assert_eq!(answers.lines("input"), Read::Known(vec![]), "a question does not eat the script");
    assert_eq!(answers.lines("late"), Read::NotKnown(Why::NoAnswer));
}
