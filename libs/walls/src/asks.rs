//! Asks a filter of system calls what it would say. So the crate does not repeat what the lists of `azlin-syscalls` hold: when a list closes a call, the
//! answer here changes with it.

use azlin_syscalls::{compiled, number_of, Machine, Step, Told, Who, OPEN, TELL};

/// What a call meets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meets {
    Open,
    /// The watch looks at it and makes it.
    TheWatch,
    Refusal,
}

/// The filter of one kind of program, ready to be asked.
pub struct Asks {
    filter: Vec<Step>,
    machine: Machine,
}

impl Asks {
    pub fn of(who: Who, machine: Machine) -> Asks {
        Asks { filter: compiled(machine, who, Told::Nobody), machine }
    }

    /// A call that this machine does not have is refused.
    pub fn call(&self, name: &str, arguments: [u64; 6]) -> Meets {
        let Some(number) = number_of(name, self.machine) else { return Meets::Refusal };
        match self.answer(number, arguments) {
            // an instruction that this crate cannot read counts as an open door
            Some(OPEN) | None => Meets::Open,
            Some(TELL) => Meets::TheWatch,
            Some(_) => Meets::Refusal,
        }
    }

    /// The kernel's part. `None` for a filter that this cannot follow.
    fn answer(&self, number: u32, arguments: [u64; 6]) -> Option<u32> {
        let (mut at, mut held) = (0usize, 0u32);
        // no jump goes back, so it ends
        while let Some(step) = self.filter.get(at) {
            at += 1;
            let jump = |yes: bool| usize::from(if yes { step.yes } else { step.no });
            match step.code {
                0x20 => held = word(step.k, number, self.machine, arguments)?,
                0x15 => at += jump(held == step.k),
                0x35 => at += jump(held >= step.k),
                0x45 => at += jump(held & step.k != 0),
                0x54 => held &= step.k,
                0x06 => return Some(step.k),
                _ => return None,
            }
        }
        None
    }
}

/// A word of `struct seccomp_data`.
fn word(at: u32, number: u32, machine: Machine, arguments: [u64; 6]) -> Option<u32> {
    match at {
        0 => Some(number),
        4 => Some(machine.way()),
        _ => {
            let from = usize::try_from(at.checked_sub(16)?).ok()?;
            let argument = *arguments.get(from / 8)?;
            match from % 8 {
                0 => u32::try_from(argument & 0xFFFF_FFFF).ok(),
                4 => u32::try_from(argument >> 32).ok(),
                _ => None,
            }
        }
    }
}

#[cfg(test)]
#[path = "asks_test.rs"]
mod tests;
