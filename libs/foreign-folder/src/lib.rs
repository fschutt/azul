//! Looks at a folder that somebody else wrote, and starts no program that the folder names.
//!
//! A checkout from the internet, a folder in a shared drive or an unpacked archive can hold files that programs obey. Examples:
//!
//! | File | What it can say | Who obeys |
//! | --- | --- | --- |
//! | `.git/config` | `filter.x.clean`, `core.fsmonitor`, `core.sshCommand` = a program | `git status`, and also the library gix |
//! | `rust-toolchain.toml` | `path` = the folder with the compiler | `rustfmt` and `cargo` of rustup |
//!
//! So a person who only opens the folder in a file manager would start a program of a stranger. This crate reads such files as data:
//!
//! - [`Repository`] finds the repository that a folder is in, and says its branch, its remotes and, with the feature `changes`, what changed in the checkout.
//!   Only a folder with the name `.git` counts, or a file of this name that the other side confirms ([`place`]).
//! - [`formatter::formatted`] gives a text to `rustfmt` or `gofmt`, in a folder of ours.
//! - [`start::Before`] is for a fetch or a switch to another branch that the person asks for: the git of the person runs then, after a look at the settings.
//! - [`repositories_by_content`] is for a sync: git takes a folder for a repository by what it holds, whatever its name is. [`carried::carried`] says what of
//!   such a repository comes to this computer: its data, and never its settings and hooks. A sync and a copy ask it through [`incoming`].
//! - [`restored::aside`] is for a backup that becomes a folder again: the settings and hooks of its repositories come under names that git does not read.
//!
//! Nothing here opens a connection. The gate `libs/srcgate/tests/foreign_folder_gate.rs` refuses `gix::open`, the program git and `rustfmt` in
//! the other crates.
//!
//! ```no_run
//! use azlin_foreign_folder::Repository;
//!
//! match Repository::around("/Volumes/Team/design".as_ref()) {
//!     Ok(repository) => println!("{:?}", repository.head.branch()), // Some("main")
//!     Err(why) => println!("{why}"),                               // "/Volumes/Team/design is in no git repository"
//! }
//! ```

pub mod carried;
#[cfg(feature = "changes")]
pub mod changes;
pub mod formatter;
#[cfg(any(test, feature = "testing"))]
pub mod hostile;
pub mod incoming;
pub mod own;
#[cfg(feature = "changes")]
pub mod person;
pub mod place;
pub mod read;
mod repository;
pub mod restored;
pub mod settings;
#[cfg(feature = "changes")]
pub mod start;

pub use place::{repositories_by_content, Kind, NoPlace, Place};
pub use read::{Fault, Folder, Is};
pub use repository::{is_commit, Head, Remote, Repository};
