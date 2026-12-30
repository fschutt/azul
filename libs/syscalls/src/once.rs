//! A filter that lets a process start one program and then no other one.
//!
//! The filter of an engine closes before the engine begins, so it has to let one `execve` through: the one that starts the engine. Open for that one, it is
//! open for every later one. Example: an app breaks out of its engine, writes a program into its folder and starts it through the loader of the system.
//!
//! `execve` reads three arguments, and the kernel shows a filter all six. The three that nobody reads carry a word here ([`Word`]). It is made for one start,
//! the filter opens `execve` for this word only, and the start uses it. The new program cannot learn it: the kernel empties the registers when a program
//! begins, the memory of the old one is gone, and nothing prints it.

use crate::{answer, argument, begun, compiled, number_of, when, Machine, Step, Told, Who, NOT_THERE, OPEN, TELL};

/// Three random numbers of 32 bits, because a filter compares 32 bits at a time.
#[derive(Clone, Copy)]
pub struct Word(pub(crate) [u32; 3]);

/// Without the numbers: who reads them in a log could start programs.
impl std::fmt::Debug for Word {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Word")
    }
}

impl Word {
    /// The steps for `execve`: open with the three numbers, and `other` without them.
    fn asked_for(self, other: Step) -> Vec<Step> {
        let mut then = vec![answer(OPEN)];
        for (number, at) in self.0.into_iter().zip([3, 4, 5]).rev() {
            let inner = when(number, &then);
            then = vec![argument(at)];
            then.extend(inner);
        }
        then.push(other);
        then
    }
}

/// The filter of `who` ([`compiled`]), and a program starts only with `word`. This stands in front of the list, and the first answer counts, so it holds
/// for each `who`, also for one whose list has `execve` open. `execveat` does the same work under another name and is closed.
#[must_use]
pub fn compiled_once(machine: Machine, who: Who, told: Told, word: Word) -> Vec<Step> {
    let refused = answer(match told {
        Told::Nobody => NOT_THERE,
        Told::ToTheWatch => TELL,
    });
    let mut first = Vec::new();
    if let Some(number) = number_of("execve", machine) {
        first.extend(when(number, &word.asked_for(refused)));
    }
    if let Some(number) = number_of("execveat", machine) {
        first.extend(when(number, &[refused]));
    }
    let mut out = compiled(machine, who, told);
    // behind the steps that every filter begins with: they leave the number of the call to look at
    let at = begun(machine).len();
    out.splice(at..at, first);
    out
}

#[cfg(test)]
#[path = "once_test.rs"]
mod tests;
