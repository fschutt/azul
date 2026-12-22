//! The hosted network of AzCI: a job of `azci run --network azlin` runs on a server of Azlin and is paid from credits.
//!
//! Four parties, and what each has to believe:
//!
//! 1. **The client** (azci) reads the list of servers the RELEASE key signed ([`nodes`]). It connects to a server on that list
//!    only, whatever the entry answers, and gives its files to no other machine.
//! 2. **The entry** (`ci.azlin.io`, [`entry`]) finds a free server. It passes the client's signed wish for credit on to the
//!    token server and signs who runs what where ([`placement`]). It never sees a file or a command of the job.
//! 3. **The token server** holds the credit and signs the ticket (`azlin_credits::server::ticket`): what the job may cost and
//!    until when. It is the only one that knows an account.
//! 4. **The server** that runs the job ([`gate`]) takes it with a ticket and a placement for THIS server, this job and this
//!    client, once. It stops the job before the ticket is used up ([`meter`]) and sends the receipt. What it was doing is on
//!    its disk before it happens, so a server that dies ends every hold after its restart: settled when the job ran,
//!    released when it did not, never both.
//!
//! Nothing here opens a connection, reads a clock or starts a program.

pub mod entry;
pub mod gate;
pub mod keys;
pub mod meter;
pub mod nodes;
pub mod order;
pub mod placement;

/// The short name of the hosted network.
pub const SHORT_NAME: &str = "azlin";
/// Its full name, which is its address too.
pub const NAME: &str = "ci.azlin.io";

/// Whether `name` is the hosted network, by either name.
#[must_use]
pub fn is_hosted_network(name: &str) -> bool {
    let name = name.trim();
    name.eq_ignore_ascii_case(SHORT_NAME) || name.eq_ignore_ascii_case(NAME)
}

/// Whether `text` is the digest of a job as azci writes it: `sha384:` and 96 hex digits.
#[must_use]
pub fn is_spec_digest(text: &str) -> bool {
    text.strip_prefix("sha384:")
        .is_some_and(|hex| hex.len() == 96 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}
