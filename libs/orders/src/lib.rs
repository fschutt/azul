//! Orders to a program on another machine: typed, signed, meant for one machine, each carried out at most once.
//!
//! A computer of an owner or an admin (AzWorkspace, azproxy, azci) tells a program on a server what to do. The usual way is a shell script over SSH with
//! the values filled in, and a name such as `$(reboot)` is then a command. Here the app sends a value of an enum, for example
//! `Orders::OpenPort { port: 443 }`. No order holds a command or shell text.
//!
//! What an order has to be, before the program does anything:
//!
//! 1. **Signed** by a key in the list of the machine ([`Keys`]), whose role may give this order ([`OrderSet::least`]). The key of the SSH connection
//!    alone is not enough.
//! 2. **For this machine.** The program drew a random [`ServerId`] when it was claimed. A machine that is set up again gets a new one, and orders
//!    from before mean nothing to it.
//! 3. **New.** Its [`Number`] is above the last one, so a recorded order does not work twice.
//! 4. **In the same words.** Both sides name the version of the list of orders ([`SetName`]). A program with another list changes nothing.
//!
//! Every end is a variant of an enum ([`Ended`]), and "nobody knows" is one of them.
//!
//! The crate knows no order of an app. A program brings its own list ([`OrderSet`]); the orders of [`frame`] (look, keep the new settings, another
//! version of the program, another list of keys) come on top and are the same for all programs.
//!
//! The roles hold only where an SSH key may start just this program. As long as it opens a shell of root, its holder is root, whatever the list says.
//!
//! [`send`] is the half of the app, and `server` the half on the machine. [`ready`] is the way until a machine takes orders at all.

#![deny(unsafe_code)]

mod answer;
mod claim;
pub mod frame;
mod ids;
mod keys;
mod order;
pub mod ready;
mod sealed;
pub mod secret;
pub mod send;
#[cfg(unix)]
pub mod server;
mod shown;

pub use answer::{answer_line, is_answer, read_answer, Ended, Left, NoAnswer, Part, Refusal, Seen, StatePart, Unsure};
pub use claim::{Claim, ClaimEnded, ClaimNo, Claimed};
pub use ids::{Digest, HexBytes, Number, Release, ServerId};
pub use keys::{check_proof, prove, Entry, Keys, Line, NoKey, NoKeys, NoProof, Proof, PublicKey, Role, Signer, KEYS_MOST};
pub(crate) use order::{copied_path, home_path};
pub use order::{program_path, Act, Attached, Does, Head, OrderSet, SetName};
pub use sealed::{seal, Checked, NotRead, NotSealed, NotSigned, Sealed, ACT_MOST};
pub use secret::SecretText;
pub use shown::Shown;
/// For the caller of this crate: the random numbers of the system, and memory that is wiped.
pub use azul_crypto::rng::{OsRng, Rng};
pub use zeroize::Zeroizing;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(test)]
pub(crate) mod testkit;
