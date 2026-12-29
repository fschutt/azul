//! What the app of the owner can tell a server to do as root.
//!
//! [`Order`] is the whole list. An order names what is wanted and never how: there is no variant for a command, a script or a path. The app and the
//! program are built from this one type, so an order that the program does not know cannot be written in the app.
//!
//! The work behind the orders is in `server`, which runs on the server only.

#![deny(unsafe_code)]

#[cfg(unix)]
pub mod server;

use azlin_orders::OrderSet;
use serde::{Deserialize, Serialize};

/// The orders of this program. The ones that every program has (look, keep, another version, another owner) are in [`azlin_orders::frame`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {}

/// Why an order was not carried out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum No {}

impl OrderSet for Order {
    const NAME: &'static str = "azlin-root";
    const VERSION: u32 = 1;
    type Done = Done;
    type No = No;

    fn word(&self) -> &'static str {
        match *self {}
    }
}
