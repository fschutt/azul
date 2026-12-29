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

/// The account that a job runs as, or that this program runs as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Account {
    Root,
    /// A user with this number.
    User(u32),
    /// Windows has no numbers for its users.
    WithoutNumber,
}

impl Account {
    /// The account with the number `number`. A second name for number 0 is root, too.
    #[must_use]
    pub fn of(number: u32) -> Account {
        if number == 0 { Account::Root } else { Account::User(number) }
    }

    /// The account that this program runs as.
    #[must_use]
    pub fn current() -> Account {
        #[cfg(unix)]
        {
            Account::of(azul_storage::scratch::user_number())
        }
        #[cfg(not(unix))]
        {
            Account::WithoutNumber
        }
    }

    /// The user besides root whose files the account may start.
    #[must_use]
    pub fn own(self) -> Option<u32> {
        match self {
            Account::Root | Account::WithoutNumber => None,
            Account::User(number) => Some(number),
        }
    }
}

/// This computer, as far as the hook commands care.
#[derive(Clone, Debug)]
pub struct Platform {
    pub os: Os,
    pub root: RootIs,
    /// Who runs this program.
    pub account: Account,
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
            account: Account::current(),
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

    /// The path of this computer for a file that a program opens as `physical`: the way back from [`Platform::physical`].
    #[must_use]
    pub fn logical(&self, physical: &Path) -> PathBuf {
        match physical.strip_prefix(&self.root_dir) {
            Ok(rest) => Path::new("/").join(rest),
            Err(_) => physical.to_path_buf(),
        }
    }
}
