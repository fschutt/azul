//! A connection for the tests: each command is a function call on a machine that is a folder.

use std::cell::{Cell, RefCell};

use azul_crypto::rng::OsRng;

use super::{Toy, ToyWork};
use crate::{
    frame::BuiltFor,
    send::{Command, Door, Input, Processor, Reached, Way},
    server,
    testing::Bed,
    OrderSet, Release,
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Program {
    There,
    Missing,
    /// It is there and ends without a word.
    Mute,
}

/// What the key of the app opens there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Opens {
    Shell,
    /// `command="..."` stands before the key: whatever the app starts, the program for orders starts instead.
    OnlyOrders,
}

pub struct Wire {
    pub bed: Bed,
    pub line: Cell<Line>,
    /// What the machine says that it is.
    pub is: Cell<&'static str>,
    /// The version of the list of orders that the program there says it has.
    pub version: Cell<u32>,
    /// The version that it says of itself.
    pub release: Cell<Release>,
    /// Whether it is there. `sudo` ends with 1 when it is not.
    pub program: Cell<Program>,
    /// What that program was built for.
    pub built_for: Cell<BuiltFor>,
    pub opens: Cell<Opens>,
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
        let door = match self.opens.get() {
            Opens::Shell => command.door(),
            Opens::OnlyOrders => Door::Order,
        };
        let printed = match door {
            Door::Machine => format!("Welcome to Debian!\n{}\n", self.is.get()).into_bytes(),
            Door::Place => {
                let end = if line == Line::Cuts { input.len() / 2 } else { input.len() };
                *machine.file.borrow_mut() = input[..end].to_vec();
                Vec::new()
            }
            Door::Claim => {
                self.program.set(Program::There);
                crate::answer_line(&server::claim(home, machine, &mut OsRng, &mut &input[..])).unwrap().into_bytes()
            }
            Door::IsThere => match self.program.get() {
                Program::There | Program::Mute => b"there\n".to_vec(),
                Program::Missing => b"missing\n".to_vec(),
            },
            Door::LetKeyIn(_) | Door::TakeKeyOut | Door::Fixed(_) => panic!("this app sends orders only"),
            Door::Order if self.program.get() != Program::There => return Reached::Ran { code: 1, printed: Vec::new() },
            Door::Order => {
                let answer = server::order(&mut ToyWork::default(), home, machine, &mut &input[..]).line().unwrap();
                let version = |number: u32| format!("\"orders\":{number},");
                let release = |release: Release| format!("\"version\":\"{release}\"");
                let built_for = |built_for: BuiltFor| format!("\"built_for\":{}", serde_json::to_string(&built_for).unwrap());
                answer
                    .replace(&version(Toy::VERSION), &version(self.version.get()))
                    .replace(&release(Toy::RELEASE), &release(self.release.get()))
                    .replace(&built_for(BuiltFor::THIS), &built_for(self.built_for.get()))
                    .into_bytes()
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
        release: Cell::new(Toy::RELEASE),
        program: Cell::new(Program::There),
        built_for: Cell::new(BuiltFor::Linux(Processor::X86_64)),
        opens: Cell::new(Opens::Shell),
        commands: RefCell::default(),
    }
}
