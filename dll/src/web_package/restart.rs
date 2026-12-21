//! The library with the lifter, `libazulwithremill`: a program that is linked to the ordinary libazul finds it and starts itself again with
//! it, so that `AZ_BACKEND=target/MyApp.sdt ./MyApp` is all a person types.
//!
//! - Linux: `LD_PRELOAD`. The names of the first library that has them win.
//! - macOS: an inserted library does not replace the names of a library a program is linked to (two-level namespace), so the program
//!   gets a folder in `DYLD_LIBRARY_PATH` where the lifter has the name of libazul. The system takes that away from a program that is signed
//!   with a hardened runtime, and the second start notices it.
//! - Windows: a DLL is looked for beside the program first, so the program starts from a folder of links in which `azul.dll` is the lifter.
//!
//! The second start is marked. One that still has no lifter says so in a sentence and packs without it, so there is never a third.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

/// Where the lifter is, when it is not beside the program.
pub static LIFTER: &str = "AZ_LIFTER";
/// Set for the second start.
static RESTARTED: &str = "AZ_LIFTER_STARTED";

/// Whether this build has the lifter in it.
#[must_use]
pub fn has_lifter() -> bool {
    cfg!(feature = "web-transpiler")
}

/// The name of the library on this system.
fn file_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "azulwithremill.dll"
    } else if cfg!(target_os = "macos") {
        "libazulwithremill.dylib"
    } else {
        "libazulwithremill.so"
    }
}

/// The name of the ordinary library.
fn plain_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "azul.dll"
    } else {
        "libazul.dylib"
    }
}

/// What is known about this start.
pub struct Start {
    /// The program itself.
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    /// The value of `AZ_LIFTER`.
    pub asked: Option<PathBuf>,
    /// This is the second start.
    pub again: bool,
    /// The folder for downloaded parts of Azul, if the system has one.
    pub cache: Option<PathBuf>,
}

impl Start {
    /// This process.
    #[must_use]
    pub fn of_process() -> Option<Self> {
        let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let home = env("HOME").map(PathBuf::from);
        let cache = if cfg!(target_os = "windows") {
            env("LOCALAPPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            home.map(|home| home.join("Library/Caches"))
        } else {
            env("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| home.map(|home| home.join(".cache")))
        };
        Some(Self {
            program: std::env::current_exe().ok()?,
            arguments: std::env::args_os().skip(1).collect(),
            asked: env(LIFTER).map(PathBuf::from),
            again: env(RESTARTED).is_some(),
            cache: cache.map(|cache| cache.join("azul").join("lifter").join(env!("CARGO_PKG_VERSION"))),
        })
    }

    /// The library with the lifter: the one that was asked for, or one beside the program or in the cache.
    ///
    /// # Errors
    ///
    /// `AZ_LIFTER` names a file that is not there.
    pub fn library(&self) -> Result<Option<PathBuf>, String> {
        if let Some(asked) = &self.asked {
            let file = if asked.is_dir() { asked.join(file_name()) } else { asked.clone() };
            return if file.is_file() {
                Ok(Some(std::path::absolute(&file).unwrap_or(file)))
            } else {
                Err(format!("{LIFTER}={}: there is no such file", asked.display()))
            };
        }
        let beside = self.program.parent().map(Path::to_path_buf);
        Ok(beside.into_iter().chain(self.cache.clone()).map(|folder| folder.join(file_name())).find(|file| file.is_file()))
    }

    /// The command of the second start. `work` is a new folder for links, where the system needs one.
    ///
    /// # Errors
    ///
    /// The folder of links cannot be made.
    pub fn command(&self, library: &Path, work: &Path) -> std::io::Result<Command> {
        let mut command = if cfg!(target_os = "windows") {
            Command::new(links_of_program(&self.program, library, work)?)
        } else {
            let mut command = Command::new(&self.program);
            if cfg!(target_os = "macos") {
                std::fs::create_dir_all(work)?;
                link(library, &work.join(plain_name()))?;
                command.env("DYLD_LIBRARY_PATH", in_front(work.as_os_str().to_os_string(), std::env::var_os("DYLD_LIBRARY_PATH")));
            } else {
                command.env("LD_PRELOAD", in_front(library.as_os_str().to_os_string(), std::env::var_os("LD_PRELOAD")));
            }
            command
        };
        command.args(&self.arguments).env(RESTARTED, "1").env(LIFTER, library);
        Ok(command)
    }
}

/// `first:rest`
fn in_front(first: OsString, rest: Option<OsString>) -> OsString {
    let mut value = first;
    if let Some(rest) = rest.filter(|rest| !rest.is_empty()) {
        value.push(":");
        value.push(rest);
    }
    value
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

#[cfg(not(unix))]
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    // A symbolic link needs a right that a person does not have on Windows.
    std::fs::hard_link(from, to).or_else(|_| std::fs::copy(from, to).map(drop))
}

/// The files beside the program again in `work`, with the lifter under the name of libazul. Gives the program there.
fn links_of_program(program: &Path, library: &Path, work: &Path) -> std::io::Result<PathBuf> {
    /// The most files that are linked: a program in a folder with more of them (a downloads folder) is started with its own.
    const MOST: usize = 512;
    std::fs::create_dir_all(work)?;
    let folder = program.parent().unwrap_or_else(|| Path::new("."));
    let name = program.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
    link(program, &work.join(name))?;
    for entry in std::fs::read_dir(folder)?.take(MOST) {
        let entry = entry?;
        let file = entry.file_name();
        let is_library = Path::new(&file).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dll"));
        if is_library && !file.eq_ignore_ascii_case(plain_name()) && !file.eq_ignore_ascii_case(file_name()) && entry.file_type()?.is_file() {
            link(&entry.path(), &work.join(file))?;
        }
    }
    link(library, &work.join(plain_name()))?;
    Ok(work.join(name))
}

/// What to do about the lifter.
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// Pack in this process. The sentence says why there is no lifter, when a person could change it.
    Here(Option<String>),
    /// Start again with this library.
    Again(PathBuf),
}

/// Chooses.
///
/// # Errors
///
/// As [`Start::library`].
pub fn plan(start: &Start, has_lifter: bool) -> Result<Plan, String> {
    if has_lifter {
        return Ok(Plan::Here(None));
    }
    let library = start.library()?;
    Ok(match library {
        Some(library) if start.again => Plan::Here(Some(format!(
            "{} did not take the place of the libazul of this program: Azul is built into the program, or the system does not let another library in. Link the program to libazul to lift its callbacks.",
            library.display()
        ))),
        Some(library) => Plan::Again(library),
        None => Plan::Here(None),
    })
}

/// Runs the second start and gives its exit code. On Unix this process becomes it.
///
/// # Errors
///
/// It cannot be started.
pub fn again(start: &Start, library: &Path) -> Result<i32, String> {
    let work = std::env::temp_dir().join(format!("azul-lifter-{}", std::process::id()));
    let mut command = start.command(library, &work).map_err(|e| format!("the start with {} could not be prepared: {e}", library.display()))?;
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::process::CommandExt;
        // Only an error comes back.
        let error = command.exec();
        Err(format!("the program could not be started again with {}: {error}", library.display()))
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let status = command.status().map_err(|e| format!("the program could not be started again with {}: {e}", library.display()));
        let _ = std::fs::remove_dir_all(&work);
        status.map(|status| status.code().unwrap_or(1))
    }
}
