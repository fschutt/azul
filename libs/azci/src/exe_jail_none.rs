//! A system on which azci has no walls for a program of another machine (macOS): it takes none.

use std::path::Path;

use crate::{
    exe_box::{First, Most, Plan},
    own_end::Left,
};

pub const HOW: &str = "this system takes none";
const WHY: &str = "only Linux and Windows machines run programs of other machines";

pub enum Raised {}

pub fn stands() -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn most() -> Result<Most, String> {
    Err(WHY.to_string())
}

pub fn raise(_: &Plan<'_>) -> Result<Raised, String> {
    Err(WHY.to_string())
}

pub fn end_of(_: &Path) -> Left {
    Left::Nothing
}

pub fn remove(job: &Path, name: &str) -> Result<(), String> {
    crate::own_lane::remove_tree(&job.join(name))
}

impl Raised {
    pub fn look(&mut self) -> Result<First, String> {
        match *self {}
    }

    pub fn end(self) -> Left {
        match self {}
    }
}
