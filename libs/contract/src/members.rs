//! The names of a drive's members: its devices, and the bridges that belong to one of them.
//!
//! An Azlin Bridge has a key and a session of its own, so it is a member. It goes with its device: the token server
//! makes its name out of the device's, takes both out together, and refuses a bridge whose device is gone. The name is
//! under the signature of the member's token, so that nobody makes a bridge belong to another device.

/// How a bridge's name starts. The token server gives such a name to a bridge only.
pub const BRIDGE_PREFIX: &str = "bridge-";
/// The `kind` in the body of `POST /v1/drives/{id}/members` that makes a bridge of the asking device.
pub const BRIDGE_KIND: &str = "bridge";
/// The length of the mark that tells two bridges of one device apart.
pub const BRIDGE_MARK_LEN: usize = 8;

/// What a member's name says.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberName<'a> {
    Device,
    /// The bridge of this device.
    BridgeOf(&'a str),
}

impl<'a> MemberName<'a> {
    /// The words of `name`.
    pub fn of(name: &'a str) -> MemberName<'a> {
        let rest = name.strip_prefix(BRIDGE_PREFIX).and_then(|rest| rest.split_once('-'));
        match rest {
            Some((mark, device)) if mark.len() == BRIDGE_MARK_LEN && !device.is_empty() => MemberName::BridgeOf(device),
            Some(_) | None => MemberName::Device,
        }
    }
}

/// The name of a new bridge of `device`: `bridge-<mark>-<device>`.
#[must_use]
pub fn bridge_name(mark: &str, device: &str) -> String {
    format!("{BRIDGE_PREFIX}{mark}-{device}")
}

#[cfg(test)]
#[path = "members_test.rs"]
mod members_test;
