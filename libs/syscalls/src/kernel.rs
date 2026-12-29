//! What a kernel has that this program does not know. The filter names what is open, so a new call of a new kernel reaches nobody; here it gets a name, and
//! somebody can look at it. `kernel.txt` is what somebody has looked at; `kernel.py` compares it with the source of a kernel, also the operations inside
//! `prctl` and `ioctl`, which a running kernel does not tell.

use std::{collections::BTreeSet, io};

use crate::{part_of, Machine, Who};

static KNOWN: &str = include_str!("kernel.txt");

/// The operations of `prctl` that `who` may ask for.
pub(crate) fn settings(who: Who) -> Vec<u32> {
    let open = |word: &str| match who {
        Who::Job { .. } => matches!(word, "engine" | "job" | "host"),
        // PR_SET_PDEATHSIG: the host ends its sandboxes with itself that way. An engine could switch it off and run on after azrun has ended.
        Who::Host => matches!(word, "engine" | "host"),
        Who::Engine | Who::CiEngine(_) => word == "engine",
    };
    let read = |line: &str| {
        let mut words = line.split(' ').skip(1);
        let (value, whose) = (words.next()?, words.next()?);
        let number = value.strip_prefix("0x").map_or_else(|| value.parse(), |hex| u32::from_str_radix(hex, 16)).ok()?;
        open(whose).then_some(number)
    };
    part_of(KNOWN, "prctl").filter_map(read).collect()
}

/// The arguments of the call `name` that the kernel reads with all their 64 bits (`!` in the part `details`): there the upper half counts too.
pub(crate) fn wide(name: &str) -> Vec<u32> {
    let line = part_of(KNOWN, "details").find(|line| line.split(' ').next() == Some(name)).unwrap_or_default();
    line.split(' ').filter_map(|word| word.strip_suffix('!')?.split(':').next()?.parse().ok()).collect()
}

/// The arguments of the call `name` that say what it does: the number of each, and whether the choice stands behind a pointer. `None`: nobody has read this
/// call in the source of the kernel.
#[cfg(test)]
pub(crate) fn choices(name: &str) -> Option<Vec<(u32, bool)>> {
    let line = part_of(KNOWN, "details").find(|line| line.split(' ').next() == Some(name))?;
    line.split(' ').skip(1).filter(|word| *word != "-").map(|word| Some((word.split(':').next()?.parse().ok()?, word.ends_with('*')))).collect()
}

/// The calls in the table of symbols `symbols` (`/proc/kallsyms`) that this program does not know, by name.
#[must_use]
pub fn unknown(symbols: &str, machine: Machine) -> Vec<String> {
    let start = match machine {
        Machine::X86_64 => "__x64_sys_",
        Machine::Arm64 => "__arm64_sys_",
    };
    let known: BTreeSet<&str> = part_of(KNOWN, "calls").flat_map(|line| line.split(' ').step_by(3)).chain(part_of(KNOWN, "symbols")).collect();
    // `.cold` is a part of a function that the compiler laid elsewhere
    let called = symbols.lines().filter_map(|line| line.split_ascii_whitespace().nth(2)?.strip_prefix(start)?.split('.').next());
    called.filter(|name| !known.contains(name)).map(str::to_string).collect::<BTreeSet<_>>().into_iter().collect()
}

/// The calls of the kernel that runs here that this program does not know.
///
/// # Errors
///
/// The error of the system, or [`io::ErrorKind::Unsupported`] for a kernel that does not say which calls it has, and for another machine.
pub fn unknown_here() -> io::Result<Vec<String>> {
    let machine = Machine::here().ok_or(io::ErrorKind::Unsupported)?;
    let symbols = std::fs::read_to_string("/proc/kallsyms")?;
    if !symbols.contains("_sys_read") {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(unknown(&symbols, machine))
}

#[cfg(test)]
#[path = "kernel_test.rs"]
mod tests;
