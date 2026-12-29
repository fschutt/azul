//! A connection for the tests: each command is a function call on a machine that is a folder.

use std::cell::{Cell, RefCell};

use azul_crypto::rng::OsRng;

use super::{Toy, ToyWork};
use crate::{
    send::{Command, Door, Input, Reached, Way},
    server,
    testing::Bed,
    OrderSet,
};

/// What becomes of the connection.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Good,
    /// The answer is lost.
    LosesTheAnswer,
    Closed,
    /// Only a part of the file arrives.
    Cuts,
}

pub struct Wire {
    pub bed: Bed,
    pub line: Cell<Line>,
    /// What the machine says that it is.
    pub is: Cell<&'static str>,
    /// The version of the list of orders that the program there says it has.
    pub version: Cell<u32>,
    pub commands: RefCell<Vec<String>>,
}

impl Wire {
    /// The doors that were used since the last question, by the last word of each command.
    pub fn used(&self) -> Vec<String> {
        self.commands.take().iter().map(|text| if text.contains("cat >") { "copy" } else { text.rsplit(' ').next().unwrap() }.to_string()).collect()
    }
}

impl Way for Wire {
    type Error = ();

    fn start(&self, command: Command, input: Input<'_>) -> Reached<()> {
        let line = self.line.get();
        if line == Line::Closed {
            return Reached::NotStarted(());
        }
        let input = input.whole().unwrap();
        self.commands.borrow_mut().push(command.text());
        let (home, machine) = (&self.bed.home, &self.bed.machine);
        let printed = match command.door() {
            Door::Machine => format!("Welcome to Debian!\n{}\n", self.is.get()).into_bytes(),
            Door::Place => {
                let end = if line == Line::Cuts { input.len() / 2 } else { input.len() };
                *machine.file.borrow_mut() = input[..end].to_vec();
                Vec::new()
            }
            Door::Claim => crate::answer_line(&server::claim(home, machine, &mut OsRng, &mut &input[..])).unwrap().into_bytes(),
            Door::Order => {
                let answer = server::order(&mut ToyWork::default(), home, machine, &mut &input[..]).line().unwrap();
                let version = |number: u32| format!("\"orders\":{number},");
                answer.replace(&version(Toy::VERSION), &version(self.version.get())).into_bytes()
            }
        };
        if line == Line::LosesTheAnswer { Reached::Broke(()) } else { Reached::Ran { code: 0, printed } }
    }
}

pub fn wire(name: &str) -> Wire {
    Wire {
        bed: Bed::new(name, Toy::NAME),
        line: Cell::new(Line::Good),
        is: Cell::new("Linux x86_64"),
        version: Cell::new(Toy::VERSION),
        commands: RefCell::default(),
    }
}
