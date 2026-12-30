//! The half on the machine: a program that runs as root and does nothing but the orders of the people in its list of keys.
//!
//! A program brings its list of orders and the work behind each of them ([`Work`]), and its `main` is one line:
//!
//! ```ignore
//! fn main() -> std::process::ExitCode {
//!     azlin_orders::server::main(Root)
//! }
//! ```
//!
//! It is started with one word, its door. The words are constant, so nothing that a person typed is ever a part of a command:
//!
//! | Door | Who | What |
//! |---|---|---|
//! | `claim` | the app, once, right after it copied the program | takes the public key of the first owner |
//! | `order` | the app, over SSH | carries out one order from the standard input |
//! | `undo` | a timer of systemd | puts back settings that nobody confirmed |
//! | `check` | the program, before another version of it takes its place | says what it is, and whether it can read the record |
//!
//! Each start is one process for one order. No process of it listens for connections.

mod accounts;
mod given;
mod home;
pub mod kernel;
mod machine;
mod place;
pub mod processes;
mod serve;
mod session;
pub mod sockets;
mod undo;

use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Write as _},
    os::fd::AsFd as _,
    process::ExitCode,
};

use azul_crypto::rng::OsRng;

pub use accounts::{account, Account};
pub use home::{Attachment, Home};
pub use kernel::{as_account, Moment, Right};
pub use machine::{system_path, system_program, Boot, Fails, Machine, NoTimer, Real};
pub use place::{Content, Place};
pub use serve::{check, claim, order, undo as put_back, Answer, Carried, CarriedBy, Desk, FileOf, Work};
pub use session::CameBy;
pub use undo::{Again, NoUndo, NotAgain, NotChanged, Undoable};

use crate::{answer_line, OrderSet, Refusal};

/// How the program was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Door {
    Order,
    Claim,
    Undo,
    Check,
}

impl Door {
    fn of(word: &OsStr) -> Option<Door> {
        match word.to_str() {
            Some("order") => Some(Door::Order),
            Some("claim") => Some(Door::Claim),
            Some("undo") => Some(Door::Undo),
            Some("check") => Some(Door::Check),
            Some(_) | None => None,
        }
    }
}

/// The `main` of a program. Its answer is one line on the standard output, and it ends with 0 when it could answer, whatever the answer is.
pub fn main<W: Work>(mut work: W) -> ExitCode {
    let mut words = std::env::args_os().skip(1);
    let door = match (words.next().as_deref().and_then(Door::of), words.next()) {
        (Some(door), None) => door,
        (Some(_) | None, _) => {
            eprintln!("{} {}: order | claim | undo | check. AzWorkspace starts this program.", W::Orders::NAME, W::Orders::RELEASE);
            return ExitCode::from(2);
        }
    };
    let home = Home::new(Place::machine(), W::Orders::NAME);
    match (kernel::harden(), std::env::set_current_dir("/")) {
        (Ok(()), Ok(())) => {}
        (Err(_), _) | (_, Err(_)) => return say(answer_line(&crate::Ended::<(), ()>::Refused(Refusal::RightsStay))),
    }
    match door {
        Door::Order => match input() {
            Ok(mut input) => say(order(&mut work, &home, &Real, &mut input).line()),
            Err(_) => ExitCode::FAILURE,
        },
        Door::Claim => match input() {
            Ok(mut input) => say(answer_line(&claim(&home, &Real, &mut OsRng, &mut input))),
            Err(_) => ExitCode::FAILURE,
        },
        Door::Undo => match put_back(&mut work, &home, &Real) {
            Ok(undo) => say(answer_line(&undo)),
            // systemd writes it into its journal and shows the unit as failed
            Err(refusal) => {
                eprintln!("{refusal:?}");
                ExitCode::FAILURE
            }
        },
        Door::Check => match check::<W>(&home, &Real) {
            Ok(facts) => say(answer_line(&facts)),
            Err(refusal) => {
                eprintln!("{refusal:?}");
                ExitCode::FAILURE
            }
        },
    }
}

/// The standard input without the buffer that std puts in front of it. An order can hold a password, and that buffer is not wiped.
fn input() -> io::Result<File> {
    io::stdin().as_fd().try_clone_to_owned().map(File::from)
}

fn say(line: Option<String>) -> ExitCode {
    let Some(line) = line else { return ExitCode::FAILURE };
    let mut out = io::stdout().lock();
    match out.write_all(line.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        // the connection is gone. The record has what came of the order
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
#[path = "main_test.rs"]
mod main_test;
