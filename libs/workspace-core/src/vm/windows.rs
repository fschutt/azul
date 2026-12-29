//! A Windows server joins the network of the runners with one line, which a person pastes into a PowerShell of the administrator there. It
//! needs no ssh. The machine then asks to join, and a person accepts it with the code that both screens show.

use std::net::Ipv4Addr;

use crate::{networks::valid_name, words::{Outcome, Words}};

/// The UDP port on which a machine of the network listens.
const PORT: u16 = 7477;

/// What the line says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Join<'a> {
    /// The network.
    pub network: &'a str,
    /// The machine of the network that the server dials: its id and its address on the internet.
    pub dial: &'a str,
    pub address: Ipv4Addr,
    /// The name of the new machine.
    pub name: &'a str,
}

impl Join<'_> {
    /// The line. Only letters, digits, `.`, `_` and `-` go into it, so nothing in it is a command of its own.
    ///
    /// # Errors
    ///
    /// `azworkspace-windows-name-invalid` for another name of the machine or of the network, or an id that is none.
    pub fn line(&self) -> Outcome<String> {
        let is_id = !self.dial.is_empty() && self.dial.bytes().all(|b| b.is_ascii_alphanumeric());
        if !valid_name(self.network) || !valid_name(self.name) || !is_id {
            return Err(Words::new("azworkspace-windows-name-invalid"));
        }
        let Join { network, dial, address, name } = self;
        Ok(format!(
            "irm https://ci.azlin.io/install.ps1 | iex; & \"$env:LOCALAPPDATA\\Programs\\azlin\\azci.exe\" native server --join {network} --at {dial}@{address}:{PORT} --name {name}"
        ))
    }

    /// The line for a run without a person at the server, for example over remote desktop: `id` is the short id of the network, for example `9c8a62`, which a
    /// person at the server types otherwise.
    ///
    /// # Errors
    ///
    /// As [`Join::line`], also for an id with another sign than a letter or a digit.
    pub fn line_with_id(&self, id: &str) -> Outcome<String> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(Words::new("azworkspace-windows-name-invalid"));
        }
        Ok(format!("{} --id {id}", self.line()?))
    }
}

#[cfg(test)]
#[path = "windows_test.rs"]
mod windows_test;
