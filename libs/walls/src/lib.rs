//! The locks around a program that runs the code of strangers.
//!
//! [`May`] says what the program may do. Everything that it does not name is closed. [`locks`] says for each [`Which`] what this machine makes of it:
//! a [`Lock`] is held, or the machine does not offer it ([`Lack`]), or something is wrong ([`Fault`]). [`start`] starts the program behind the locks.
//!
//! - A [`Fault`] is always the end: the program does not start.
//! - A [`Lack`] is put to the caller, whose [`Policy`] names each one. A new one does not compile until every caller has decided. [`accept_none`] is
//!   for a machine that runs the code of others.
//! - Its environment is [`Variables`], which begins empty. This crate never reads the one of its own process.
//!
//! On Linux the locks are Landlock, the filter of system calls (`azlin-syscalls`), `no_new_privs`, a session of its own and the limits of a process. On
//! Windows they are a container, a job object and the switches of a process. For macOS nothing is built yet, and [`start`] says so with a [`Fault`].
//!
//! What is not here: which program gets which folder, the root and the mounts of a box, memory and processors (cgroups), and the words for people.

#[cfg(target_os = "linux")]
mod asks;
#[cfg(target_os = "linux")]
pub mod landlock;
mod lock;
#[cfg(target_os = "linux")]
mod lock_linux;
mod may;
pub mod offers;
pub mod process;
mod sys_process;
#[cfg(target_os = "linux")]
mod sys_linux;
#[cfg(target_os = "linux")]
use sys_linux as system;
#[cfg(windows)]
mod container_windows;
#[cfg(windows)]
mod lock_windows;
#[cfg(windows)]
mod sys_windows;
#[cfg(windows)]
use sys_windows as system;
#[cfg(not(any(target_os = "linux", windows)))]
mod sys_none;
#[cfg(not(any(target_os = "linux", windows)))]
use sys_none as system;
pub mod variables;

pub use azlin_syscalls::{Internet, Local, Refused, Sockets, Who};
pub use lock::{accept_none, Answer, By, Fault, Field, Lack, Lock, Locks, NotStarted, Policy, Seen, Step, Which};
pub use may::{Around, Files, Heard, Io, Limits, May, Memory, Net, OwnProcess, Parent, System, To, User, Words};
pub use offers::Offers;
pub use process::{Process, Runs};
pub use system::{locks, start, Child, Started};
#[cfg(windows)]
pub use system::{Job, ENDED};
pub use variables::{Secret, Variables};
