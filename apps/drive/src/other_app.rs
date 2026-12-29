//! The programs of other apps that AzDrive starts: AzTerm in a folder, AzWorkspace for a website.
//!
//! AzDrive started whatever file `AzTerm.exe` lay beside it. A person who runs AzDrive out of the Downloads folder has every file there
//! that a web page sent them, and one of these could have that name (S0048). So the app that the person has started before counts, by
//! its registration in the Azlin folder. A file beside AzDrive counts only where no browser puts files.

use std::path::{Path, PathBuf};

use azul::file::FilePath;
use azul_appkit::{azlin_config, update};
use azul_storage::quarantine;

/// An app that AzDrive can start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OtherApp {
    AzTerm,
    AzWorkspace,
}

impl OtherApp {
    /// The name of its registration in the Azlin folder.
    const fn key(self) -> &'static str {
        match self {
            OtherApp::AzTerm => "term",
            OtherApp::AzWorkspace => update::MANAGER_KEY,
        }
    }

    /// The name of its file, without the ending of Windows.
    const fn file(self) -> &'static str {
        match self {
            OtherApp::AzTerm => "AzTerm",
            OtherApp::AzWorkspace => "AzWorkspace",
        }
    }

    /// Its program: the one that is registered, else the one beside AzDrive.
    pub(crate) fn program(self) -> Option<PathBuf> {
        let registered = azlin_dir().and_then(|azlin| update::program_of(&azlin, self.key()));
        registered.or_else(|| {
            let downloads = crate::path_of(FilePath::get_download_dir().into_option());
            self.beside(&std::env::current_exe().ok()?, downloads.as_deref())
        })
    }

    /// Its program in the folder of `me`: none in the folder for downloads, and none that the system has marked as a file from the internet.
    pub(crate) fn beside(self, me: &Path, downloads: Option<&Path>) -> Option<PathBuf> {
        let folder = me.parent()?;
        let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if downloads.is_some_and(|downloads| real(folder).starts_with(real(downloads))) {
            return None;
        }
        let program = folder.join(format!("{}{}", self.file(), std::env::consts::EXE_SUFFIX));
        (program.is_file() && !quarantine::is_marked(&program)).then_some(program)
    }
}

/// The Azlin folder of this computer.
pub(crate) fn azlin_dir() -> Option<PathBuf> {
    let home = crate::path_of(FilePath::get_home_dir().into_option());
    azlin_config::config_path(std::env::var(azlin_config::CONFIG_VAR).ok().as_deref(), home.as_deref()).as_deref().and_then(Path::parent).map(Path::to_path_buf)
}

#[cfg(test)]
#[path = "other_app_test.rs"]
mod other_app_test;
