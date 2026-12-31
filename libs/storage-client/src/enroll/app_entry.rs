//! What a program of ours writes into the team log for the same program of the others.
//!
//! *Example.* Anna sets a mail server up, and her laptop writes its address ([`tell_the_team`]). Bob opens AzMail and types his address
//! and his password, and AzMail finds the server ([`TeamLog::told_by_an_admin`]).
//!
//! The servers keep such an entry without a look into it, and every member may sign one. Mallory is a member as well. With an
//! address of his own he would get Bob's password. So only what an owner or an admin wrote is read here, and not what was
//! signed on a device that was lost.
//!
//! The servers read the log, and an entry stays in it for good. So it is no place for a secret, nor for the name of a person.

use azlin_seams::{DeviceId, Entropy};
use azlin_teamlog::{AppName, Op, OpName, RawEntry, Refusal, Role, Signer, TeamState, Wipe};
use azlin_wire::verbs::TeamChange;

use super::{
    entry::{Inside, NoEntry},
    person::only_entries,
};
use crate::signed_in::TeamLog;

/// The change that writes `body` for the program `name`. It takes the place of what was written before under this name. An empty
/// `body` says that there is no such thing any more.
///
/// # Errors
///
/// The person of this device is neither an owner nor an admin, so nobody would read it. Or `body` is longer than
/// [`APP_BODY_MAX`](azlin_teamlog::APP_BODY_MAX), or this device is not in the account.
pub fn tell_the_team(
    inside: &Inside<'_>,
    name: &AppName,
    body: Vec<u8>,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    let signer = inside.own()?.member;
    let role = inside.log.member(&signer).map(|member| member.role);
    if !role.is_some_and(is_heard) {
        let op = OpName::App;
        return Err(Refusal::RoleMaySignNo { op, role }.into());
    }
    let told = Op::App {
        name: name.clone(),
        body,
    };
    Ok(only_entries(inside.sign(vec![told], ent)?.entries)?)
}

impl TeamLog {
    /// What was written last under this name by somebody who was an owner or an admin at that moment. `None`: nobody wrote
    /// anything.
    ///
    /// He may have left since. What he wrote counts until another one writes something else, like his other orders.
    ///
    /// Example of what does not count: Anna's phone was stolen, and the thief wrote an address with it. Anna takes the phone out as
    /// lost ([`Wipe::Erase`]). From then on the address from before is read. Anna may have written a good one on the phone as
    /// well, and nobody can tell the two apart, so she writes it again.
    #[must_use]
    pub fn told_by_an_admin(&self, name: &AppName) -> Option<&[u8]> {
        let team = self.at(self.signed()?);
        let told = self.entries().filter_map(|entry| match &entry.op {
            Op::App { name: its, body } if its == name => Some((entry, body)),
            _another_order => None,
        });
        let heard = told.filter(|(entry, _)| self.is_from_an_admin(&team, entry));
        heard.last().map(|(_, body)| body.as_slice())
    }

    /// Whether the signer was an owner or an admin when the servers took the entry. `team` is the team as it is now: it knows what
    /// everybody was before.
    fn is_from_an_admin(&self, team: &TeamState, entry: &RawEntry) -> bool {
        let Signer::Device(device) = entry.signer else {
            return false;
        };
        if self.was_lost(team, &device) {
            return false;
        }
        let (Ok(then), Some(time)) = (team.at_place(entry.seq), self.time_of(entry.seq)) else {
            return false;
        };
        let signer = then.device(&device).map(|device| device.member);
        let signer = signer.and_then(|member| then.member_at(&member, time));
        signer.is_some_and(|signer| is_heard(signer.role))
    }

    /// Whether the device was taken out as a lost one. One that was replaced ([`Wipe::Keep`]) was always with its owner.
    fn was_lost(&self, team: &TeamState, device: &DeviceId) -> bool {
        let Some(place) = team.device(device).and_then(|device| device.out_from) else {
            return false;
        };
        let mut out = self.entries().filter(|entry| entry.seq == place);
        out.any(|entry| match &entry.op {
            Op::DeviceRemove { wipe, .. } => match wipe {
                Wipe::Erase => true,
                Wipe::Keep => false,
            },
            _another_order => false,
        })
    }
}

/// Whether the others go by what somebody with this role writes.
const fn is_heard(role: Role) -> bool {
    match role {
        Role::Owner | Role::Admin => true,
        Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest => false,
    }
}

#[cfg(test)]
#[path = "app_entry_test.rs"]
mod tests;
