//! A graphics driver that ends the app ends it once.
//!
//! What a driver answers wrongly is an error, and an error leads to the CPU renderer. A driver
//! that crashes, or a check inside WebRender that fails, ends the program: a shipped app has no
//! way back from there. So the first window that wants the GPU writes a mark into the cache
//! folder, and the first picture on the screen takes it away. A start that finds the mark knows
//! that the last one never came to its picture, and draws on the CPU.
//!
//! Not for good: a computer that was switched off in that second leaves the same mark, and a new
//! driver may be whole. After [`starts_on_the_cpu`] starts the GPU is tried once more.

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

/// What a window that wants the GPU does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Verdict {
    TryTheGpu,
    /// An earlier start ended before its first picture.
    DrawOnTheCpu,
}

/// How far this run of the app is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// No window wanted the GPU yet.
    NotAsked,
    /// A window makes its GPU renderer; the mark is in the folder.
    Trying,
    /// A picture of the GPU is on the screen, or nothing can be remembered.
    Passed,
    /// This run draws on the CPU, all windows of it.
    Refused,
}

/// What the mark says: two numbers in a text file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mark {
    /// Starts that ended before their first picture.
    ended: u32,
    /// Starts on the CPU since the last of them.
    waited: u32,
}

/// After how many starts on the CPU the GPU is tried again, when it ended the app `ended` times.
fn starts_on_the_cpu(ended: u32) -> u32 {
    8_u32.saturating_pow(ended)
}

impl Mark {
    /// A mark that cannot be read is one all the same: somebody wrote it and never took it away.
    fn parse(text: &str) -> Self {
        let mut numbers = text.split_whitespace().map(str::parse::<u32>);
        match (numbers.next(), numbers.next()) {
            (Some(Ok(ended)), Some(Ok(waited))) if ended > 0 => Self { ended, waited },
            _ => Self {
                ended: 1,
                waited: 0,
            },
        }
    }

    fn text(self) -> String {
        format!("{} {}\n", self.ended, self.waited)
    }
}

/// The trial of the GPU of one run of an app, shared by all its windows
/// (`AppShared::gpu_trial`).
#[derive(Debug)]
pub struct GpuTrial {
    /// Where the mark lies; `None` for a run that remembers nothing (a test, a system without a
    /// cache folder).
    mark: Option<PathBuf>,
    stage: Mutex<Stage>,
}

impl GpuTrial {
    /// A run that remembers nothing: the GPU is always tried.
    #[must_use]
    pub const fn that_remembers_nothing() -> Self {
        Self::with_mark(None)
    }

    /// The trial of the program that runs, its mark in `folder`.
    #[must_use]
    pub fn of_this_program(folder: Option<&Path>) -> Self {
        let program = std::env::current_exe().ok();
        Self::with_mark(
            folder
                .zip(program)
                .map(|(folder, program)| folder.join(mark_name(&program))),
        )
    }

    const fn with_mark(mark: Option<PathBuf>) -> Self {
        Self {
            mark,
            stage: Mutex::new(Stage::NotAsked),
        }
    }

    /// Asked by a window before it makes anything of the GPU. All windows of a run get the
    /// answer of the first.
    pub fn begin(&self) -> Verdict {
        let mut stage = self.stage.lock().unwrap_or_else(PoisonError::into_inner);
        if *stage == Stage::NotAsked {
            *stage = self.ask();
        }
        match *stage {
            Stage::Refused => Verdict::DrawOnTheCpu,
            Stage::NotAsked | Stage::Trying | Stage::Passed => Verdict::TryTheGpu,
        }
    }

    /// Reads the mark of the runs before this one and writes the one of this run.
    fn ask(&self) -> Stage {
        let Some(path) = &self.mark else {
            return Stage::Passed;
        };
        let (mark, stage) = match std::fs::read(path) {
            Ok(bytes) => {
                let mark = Mark::parse(&String::from_utf8_lossy(&bytes));
                if mark.waited < starts_on_the_cpu(mark.ended) {
                    let waited = mark.waited + 1;
                    (Mark { waited, ..mark }, Stage::Refused)
                } else {
                    let ended = mark.ended.saturating_add(1);
                    (Mark { ended, waited: 0 }, Stage::Trying)
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let first = Mark {
                    ended: 1,
                    waited: 0,
                };
                (first, Stage::Trying)
            }
            Err(e) => {
                crate::plog_warn!("[GPU] {} cannot be read: {e}", path.display());
                return Stage::Passed;
            }
        };
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(path, mark.text()));
        match (written, stage) {
            (Ok(()), stage) => stage,
            // Without a mark this run is not remembered, whatever comes of it.
            (Err(e), Stage::Trying) => {
                crate::plog_warn!("[GPU] {} cannot be written: {e}", path.display());
                Stage::Passed
            }
            (Err(e), stage) => {
                crate::plog_warn!("[GPU] {} cannot be written: {e}", path.display());
                stage
            }
        }
    }

    /// A picture of the GPU is on the screen, or the app got as far as it goes without one (a
    /// hidden window, a renderer that said no). Called with every picture, it does something
    /// once.
    pub fn passed(&self) {
        let mut stage = self.stage.lock().unwrap_or_else(PoisonError::into_inner);
        if *stage != Stage::Trying {
            return;
        }
        *stage = Stage::Passed;
        if let Some(path) = &self.mark {
            if let Err(e) = std::fs::remove_file(path) {
                crate::plog_warn!(
                    "[GPU] {} stays, the next start draws on the CPU: {e}",
                    path.display()
                );
            }
        }
    }
}

/// An app that comes to its ordinary end did not crash.
impl Drop for GpuTrial {
    fn drop(&mut self) {
        self.passed();
    }
}

/// The name of the mark of `program`: its file name for a person who looks, and a number of its
/// whole path, since two programs may have one name.
fn mark_name(program: &Path) -> String {
    use std::hash::{Hash as _, Hasher as _};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    program.hash(&mut hasher);
    let name: String = program
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(40)
        .collect();
    format!("{name}-{:016x}", hasher.finish())
}

#[cfg(test)]
#[path = "gpu_trial_test.rs"]
mod tests;
