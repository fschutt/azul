//! A system without programs, for example a web page: every start answers `Unsupported`.

use std::{
    io,
    process::{Child, Command},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    OfThisThread,
    OfTheValue,
    InOurSession,
}

pub struct Tree;

pub fn start(_command: &mut Command, _life: Life) -> io::Result<(Child, Tree)> {
    Err(io::ErrorKind::Unsupported.into())
}

pub fn start_alone(command: &mut Command) -> io::Result<(Child, Tree)> {
    start(command, Life::OfTheValue)
}

pub fn has_ended(child: &mut Child) -> io::Result<bool> {
    Ok(child.try_wait()?.is_some())
}

pub fn is_for_another_machine(_error: &io::Error) -> bool {
    false
}

impl Tree {
    pub fn ask(&self, _child: &Child) -> bool {
        false
    }

    pub fn let_go(&self) {}

    pub fn end(&self, child: &mut Child) {
        drop(child.kill());
    }
}
