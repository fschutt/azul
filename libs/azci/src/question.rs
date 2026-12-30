//! A short question to another program, for example `node --version` or `ssh-keygen -F HOST`.

use std::{path::PathBuf, time::Duration};

use azlin_run_program::{Cap, Env, Input, Output, Program, Run, Time, Zeroizing, SYSTEM};

/// Each of them answers at once. A program that waits for something else, for example for a home folder on a server that is gone, is ended.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);
/// More than any answer has. `ps` names all the processes of the machine.
const LONGEST: usize = 4 << 20;

/// Where `gh` is started: not in the folder that azci was started in, because gh asks git there, and git obeys the settings of the repository. A
/// repository of another account in this folder is refused by git.
pub fn away_from_repositories() -> PathBuf {
    std::env::temp_dir()
}

/// What the program printed, when it ended with 0. It gets no variable with a secret of a job, and what it says on its error output is dropped.
pub fn answer(program: Program, words: &[&str]) -> Option<String> {
    answer_to(program, words, Input::Closed)
}

/// As [`answer`], and the program reads this text.
pub fn answer_to_text(program: Program, words: &[&str], text: &str) -> Option<String> {
    answer_to(program, words, Input::Bytes(Zeroizing::new(text.as_bytes().to_vec())))
}

fn answer_to(program: Program, words: &[&str], input: Input) -> Option<String> {
    let run = Run::new(program, words, Env::ours(&[SYSTEM]), Time::AtMost(ANSWER_WITHIN)).input(input);
    let ran = run.out(Output::Kept(Cap::first(LONGEST))).err(Output::Dropped).run().ok()?;
    ran.went_well().then(|| ran.out.text().into_owned())
}

#[cfg(all(test, unix))]
#[path = "question_test.rs"]
mod tests;
