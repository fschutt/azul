//! What the program `azlin-rdp-setup` and the app that starts it say to each other.
//!
//! The program signs in to a Windows server over remote desktop. It holds the code that takes the messages of the server apart, and the server is a stranger
//! until it is set up. So this code runs in a process of its own that can do one thing: read lines and answer them. The connection to the server belongs to the
//! app, which passes the bytes on. A server that takes the program over therefore reaches itself, through the app, and no other machine, no file and no key
//! store.
//!
//! ```text
//! app      -> {"Look":{"host":"198.51.100.7","limits":{...}}}
//! program  <- {"send":"AwAAEw7gAAA...","events":[],"then":{"Waits":{"until":30000}}}
//! app      -> {"Bytes":{"at":31,"bytes":"AwAAEw7QAAA..."}}
//! program  <- {"send":"","events":[],"then":{"Over":{"Looked":{...}}}}
//! ```
//!
//! The program begins with one line of its own ([`Ready`]). Then the app says something ([`Ask`]) and the program answers ([`Answer`]), in turn, until the
//! answer says that it is over.
//!
//! **Both ends check what they read.** A line has a length limit ([`MOST_ASK`], [`MOST_ANSWER`]). The types with a rule cannot be made against it, also not from
//! a line: a [`Text`] has no control signs, a [`Picture`] has as many bytes as its size says, a [`Job`] is one line. For the app the program is a stranger too.
//!
//! **The password** goes over the pipe and nowhere else: a program's arguments and variables can be seen by other programs. The lines that hold one are wiped
//! from the memory after use.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unreachable, clippy::todo, clippy::unimplemented))]

mod certificate;
mod job;
mod limits;
mod line;
mod outcome;
mod text;

pub use certificate::{fingerprint, Certificate, Exchange, MOST_CERTIFICATE};
pub use job::{Account, Job, NoJob, Password};
pub use limits::Limits;
pub use line::{read, Answer, Ask, Bad, Bytes, Lock, Ready, Then, MOST_ANSWER, MOST_ASK, MOST_BYTES};
pub use outcome::{At, End, Event, Look, NewPassword, Part, Picture, Refusal, Stop, TooMuch, Way, Why};
pub use text::Text;

/// The file name of the program, without the ending that Windows has.
pub const PROGRAM: &str = "azlin-rdp-setup";
