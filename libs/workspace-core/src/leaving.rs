//! An owner does not go at once. When one owner wants another one out of a shared workspace, or in a lower role, he asks for it, and it can be done
//! [`OWNER_WAIT_SECS`] later. Until then the other one can say no.
//!
//! Example: somebody sits down at Anna's open computer and wants to throw out Ben, who is an owner as well. Ben hears of it at his next look, presses
//! "I stay", and has two days to take that computer out.
//!
//! The same way puts a workspace right that was shared under the wrong name ([`Workspace::hand_over`]): the right person becomes an owner, and the
//! wrong one can be taken out two days later.
//!
//! The wait is a rule of the signed list ([`crate::team`]), and each computer judges the lines by it. The time is the one of the line that asks for it,
//! and not the one that the entry says.

use crate::{
    admin_model::{Person, Role, Workspace},
    words::{Outcome, Words},
};

/// How long an owner stays after another one asked that he goes.
pub static OWNER_WAIT_SECS: u64 = 48 * 3600;

/// How far it is with an owner who shall go, or get a lower role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaving {
    /// Nothing has to be waited for: somebody who is no owner, an owner whom nobody came in as, the person himself, or the time is over.
    AtOnce,
    /// An owner, and nobody asked for it yet.
    NotAsked,
    /// It can be done from this time on, in seconds since 1970.
    From(u64),
}

/// Whether this person is an owner whom somebody came in as: only then there is somebody who could say no.
fn is_owner_who_is_in(person: &Person) -> bool {
    person.role == Role::Owner && person.member.is_some()
}

impl Workspace {
    /// How far it is with `person`, when the person `me` wants to take them out at the time `now`.
    #[must_use]
    pub fn leaving(&self, person: &str, me: &str, now: u64) -> Leaving {
        let Some(one) = self.person(person).filter(|one| is_owner_who_is_in(one) && one.id != me) else { return Leaving::AtOnce };
        match one.leaves_at {
            None => Leaving::NotAsked,
            Some(at) if at > now => Leaving::From(at),
            Some(_) => Leaving::AtOnce,
        }
    }

    /// Asks that an owner goes. Whoever asks a second time changes nothing: the time of the first one holds.
    ///
    /// # Errors
    ///
    /// No such person (`azworkspace-model-unknown`), somebody who can go without it (`azworkspace-owner-no-wait`), or nobody would be left who can open
    /// the workspace.
    pub fn ask_to_leave(&mut self, person: &str, now: u64) -> Outcome<()> {
        self.check_role(person, Role::Member)?;
        let one = self.owner_who_is_in(person)?;
        one.leaves_at = one.leaves_at.or(Some(now.saturating_add(OWNER_WAIT_SECS)));
        Ok(())
    }

    /// An owner stays: he said no, or whoever asked takes it back.
    ///
    /// # Errors
    ///
    /// No such person, or nobody waits for this one to go.
    pub fn let_stay(&mut self, person: &str) -> Outcome<()> {
        self.owner_who_is_in(person)?.leaves_at = None;
        Ok(())
    }

    /// The workspace was shared as `wrong`, and belongs to `right`. `right` is an owner from now on, and `wrong` can be taken out after the wait, by an
    /// owner who came in: that is `right`, as soon as they opened the invitation. Example: Maria shared the workspace while her account hung on Lena's
    /// entry. She makes her own entry the owner, opens the invitation for it, and removes the entry with the wrong name two days later.
    ///
    /// # Errors
    ///
    /// No such person, or `wrong` is no owner who is in (`azworkspace-owner-no-wait`). Nothing is changed then.
    pub fn hand_over(&mut self, wrong: &str, right: &str, now: u64) -> Outcome<()> {
        if wrong == right {
            return Err(Words::new("azworkspace-groups-pick-person"));
        }
        self.check_role(right, Role::Owner)?;
        let one = self.owner_who_is_in(wrong)?;
        one.leaves_at = one.leaves_at.or(Some(now.saturating_add(OWNER_WAIT_SECS)));
        self.set_role(right, Role::Owner)
    }

    fn owner_who_is_in(&mut self, person: &str) -> Outcome<&mut Person> {
        let unknown = || Words::new("azworkspace-model-unknown").arg("what", person);
        let id = self.person(person).ok_or_else(unknown)?.id.clone();
        let one = self.people.iter_mut().find(|one| one.id == id).ok_or_else(unknown)?;
        if is_owner_who_is_in(one) { Ok(one) } else { Err(Words::new("azworkspace-owner-no-wait")) }
    }
}

#[cfg(test)]
#[path = "leaving_test.rs"]
mod tests;
