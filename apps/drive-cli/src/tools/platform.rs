//! What the commands that install things need to know about this computer: which operating system,
//! where this program is, and where the root of the file system is. The last one is a seam: the
//! hook commands name every path as the computer sees it (`/etc/systemd/system/...`, so that the
//! text of a unit is right) and reach the file through [`Platform::physical`], so a test can work in
//! a folder that stands for `/`.

use std::path::{Path, PathBuf};

/// The operating systems the schedulers are known for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    Macos,
    Windows,
}

impl Os {
    /// The system this program was built for.
    #[must_use]
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Os::Linux => "Linux",
            Os::Macos => "macOS",
            Os::Windows => "Windows",
        }
    }
}

/// Who root is. A test has no root: the user that runs it stands for root, on a disk that is a folder of the test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RootIs {
    pub uid: u32,
    /// A group whose right to write does not count. There is none on a real computer; the folders of a test can be writable for
    /// the group of the user.
    pub group: Option<u32>,
}

impl RootIs {
    /// The root of a computer.
    pub const SYSTEM: RootIs = RootIs { uid: 0, group: None };

    /// The owner of the folder `dir` of a test.
    ///
    /// # Panics
    ///
    /// When the folder is not there.
    #[cfg(test)]
    #[must_use]
    pub fn owner_of(dir: &Path) -> RootIs {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = std::fs::metadata(dir).expect("the folder of the test");
            RootIs { uid: meta.uid(), group: Some(meta.gid()) }
        }
        #[cfg(not(unix))]
        {
            let _ = dir;
            RootIs::SYSTEM
        }
    }
}

/// This computer, as far as the hook commands care.
#[derive(Clone, Debug)]
pub struct Platform {
    pub os: Os,
    pub root: RootIs,
    /// The folder that stands for `/`; `/` itself outside of tests.
    pub root_dir: PathBuf,
    /// This program, as the scheduler must call it.
    pub exe: PathBuf,
}

impl Platform {
    /// The computer this runs on.
    #[must_use]
    pub fn system() -> Platform {
        Platform {
            os: Os::current(),
            root: RootIs::SYSTEM,
            root_dir: PathBuf::from("/"),
            exe: std::env::current_exe().unwrap_or_else(|_| PathBuf::from("azdrive")),
        }
    }

    fn is_real_root(&self) -> bool {
        self.root_dir == Path::new("/") || self.root_dir.as_os_str().is_empty()
    }

    /// The file that a path of this computer is, for a program that opens it.
    #[must_use]
    pub fn physical(&self, logical: &Path) -> PathBuf {
        if self.is_real_root() {
            return logical.to_path_buf();
        }
        let text = logical.to_string_lossy();
        self.root_dir.join(text.trim_start_matches(['/', '\\']))
    }
}
