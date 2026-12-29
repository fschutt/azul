use std::cell::RefCell;

use super::*;

fn not(name: &str, why: Why) -> Result<(), NotStarted> {
    Err(NotStarted { program: name.to_string(), why })
}

#[test]
fn the_first_terminal_of_the_computer_opens_and_a_computer_without_one_says_so() {
    let asked = RefCell::new(Vec::new());
    let started = first_there(|name, _| {
        asked.borrow_mut().push(name);
        if name == "ptyxis" { Ok(()) } else { not(name, Why::NoSuchProgram) }
    });
    assert_eq!((started, asked.into_inner()), (Ok(()), vec!["xdg-terminal-exec", "x-terminal-emulator", "ptyxis"]));
    assert_eq!(first_there(|name, _| not(name, Why::NoSuchProgram)), Err(NoTerminal::NotFound));
    // one that is there and does not start is told, and no other one opens in its place
    let refused = first_there(|name, _| not(name, if name == "kgx" { Why::NotAllowed } else { Why::NoSuchProgram }));
    assert!(matches!(refused, Err(NoTerminal::Failed(NotStarted { program, .. })) if program == "kgx"));
}
