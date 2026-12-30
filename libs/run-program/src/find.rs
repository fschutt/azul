//! Where a program is.

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

use crate::Program;

/// Where to look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Places {
    /// The folders of `PATH`.
    Path,
    /// Then the folders that a login shell usually adds: those of Homebrew, `/usr/local/bin`, `~/.local/bin` and `~/.cargo/bin`.
    PathAndUsual,
    /// The folders that only the administrator of the machine writes, and never `PATH`: `/usr/bin` and its like, `System32` on Windows. For a program
    /// that gets the rights of the administrator or the person's password: with `~/bin` first in `PATH`, a file `~/bin/sudo` would get it.
    OfTheSystem,
}

/// Why there is no path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotFound {
    Nowhere,
    /// macOS has `/usr/bin/git` on every machine. Without Apple's command line tools it is a placeholder that opens a window.
    NeedsDeveloperTools,
}

/// The path of the program `name`. On Windows `name` has no ending; `.exe` is looked for first, then `.cmd` and `.bat`, in each folder: npm puts a
/// shell script `claude` beside `claude.cmd`, and Windows cannot start the first.
///
/// # Errors
///
/// It is in none of these places.
pub fn find(name: &str, places: Places) -> Result<PathBuf, NotFound> {
    find_in(name, std::env::var_os("PATH").as_deref(), places)
}

/// As [`find`], with this value of `PATH`.
///
/// # Errors
///
/// It is in none of these places.
pub fn find_in(name: &str, path: Option<&OsStr>, places: Places) -> Result<PathBuf, NotFound> {
    let on_path = || path.map(|path| std::env::split_paths(path).collect::<Vec<PathBuf>>()).unwrap_or_default();
    let folders = match places {
        Places::Path => on_path(),
        Places::PathAndUsual => [on_path(), usual()].concat(),
        Places::OfTheSystem => of_the_system(),
    };
    among(name, &folders, &has_developer_tools)
}

/// The program `name` that was installed together with `own`, the file of a program of ours: the one in the same folder. An older one that `PATH` names first
/// is not taken for it. When there is none beside `own`, it is the one on `PATH`.
#[must_use]
pub fn installed_with(own: &Path, name: &'static str) -> Program {
    // the second is where the file is, when `own` is a link to it
    let folders: Vec<PathBuf> = [Some(own.to_path_buf()), own.canonicalize().ok()].into_iter().flatten().filter_map(|own| own.parent().map(Path::to_path_buf)).collect();
    among(name, &folders, &|| true).map_or(Program::on_path(name), Program::File)
}

/// The value of `PATH` without its empty and relative parts. `None` when no other part is there.
pub(crate) fn full_paths(path: &OsStr) -> Option<OsString> {
    let folders: Vec<PathBuf> = std::env::split_paths(path).filter(|folder| folder.is_absolute()).collect();
    std::env::join_paths(folders).ok().filter(|path| !path.is_empty())
}

/// Looks through `folders` in their order.
fn among(name: &str, folders: &[PathBuf], developer_tools: &dyn Fn() -> bool) -> Result<PathBuf, NotFound> {
    // a name with a folder in it would leave the folders of PATH
    if name.is_empty() || Path::new(name).components().count() != 1 || Path::new(name).file_name() != Some(OsStr::new(name)) {
        return Err(NotFound::Nowhere);
    }
    let mut why = NotFound::Nowhere;
    for folder in folders.iter().filter(|folder| folder.is_absolute()) {
        for ending in ENDINGS {
            let file = folder.join(format!("{name}{ending}"));
            if !is_program(&file) {
                continue;
            }
            if is_placeholder(&file) && !developer_tools() {
                why = NotFound::NeedsDeveloperTools;
                continue;
            }
            return Ok(file);
        }
    }
    Err(why)
}

#[cfg(windows)]
static ENDINGS: [&str; 3] = [".exe", ".cmd", ".bat"];
#[cfg(not(windows))]
static ENDINGS: [&str; 1] = [""];

fn is_program(file: &Path) -> bool {
    let Ok(about) = std::fs::metadata(file) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        about.is_file() && about.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    about.is_file()
}

#[cfg(not(windows))]
fn of_the_system() -> Vec<PathBuf> {
    // (NixOS keeps the programs with the rights of root in a folder of their own)
    let nixos: &[&str] = if cfg!(target_os = "linux") { &["/run/wrappers/bin", "/run/current-system/sw/bin"] } else { &[] };
    ["/usr/bin", "/bin", "/usr/sbin", "/sbin"].iter().chain(nixos).map(PathBuf::from).collect()
}

/// Windows says where its folder is; the variable `SystemRoot` can say anything.
#[cfg(windows)]
fn of_the_system() -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut room = [0u16; 512];
    // SAFETY: the room is as long as the call is told, and it writes no more.
    let length = unsafe { windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(room.as_mut_ptr(), room.len() as u32) };
    // 0 is an error, and more than the room means that nothing was written
    let path = room.get(..length as usize).filter(|path| !path.is_empty());
    path.map(|path| PathBuf::from(OsString::from_wide(path))).into_iter().collect()
}

fn usual() -> Vec<PathBuf> {
    let home = std::env::home_dir().filter(|home| home.is_absolute());
    let mut folders: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        folders.extend(["/opt/homebrew/bin", "/opt/homebrew/sbin"].map(PathBuf::from));
    }
    if cfg!(target_os = "linux") {
        folders.push("/home/linuxbrew/.linuxbrew/bin".into());
    }
    if cfg!(unix) {
        folders.extend(["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(PathBuf::from));
    }
    folders.extend(home.iter().flat_map(|home| [home.join(".local").join("bin"), home.join(".cargo").join("bin")]));
    folders
}

/// The programs of macOS that are only placeholders until Apple's command line tools are installed.
static PLACEHOLDERS: [&str; 17] =
    ["ar", "as", "c++", "cc", "clang", "clang++", "g++", "gcc", "git", "ld", "lldb", "make", "nm", "otool", "python3", "strip", "swift"];

fn is_placeholder(file: &Path) -> bool {
    cfg!(target_os = "macos") && file.parent() == Some(Path::new("/usr/bin")) && file.file_name().and_then(OsStr::to_str).is_some_and(|name| PLACEHOLDERS.contains(&name))
}

fn has_developer_tools() -> bool {
    // the link is there when somebody chose an Xcode with `xcode-select`
    ["/Library/Developer/CommandLineTools/usr/bin", "/Applications/Xcode.app/Contents/Developer/usr/bin", "/var/db/xcode_select_link/usr/bin"]
        .iter()
        .any(|folder| Path::new(folder).is_dir())
}

#[cfg(test)]
#[path = "find_test.rs"]
mod tests;
