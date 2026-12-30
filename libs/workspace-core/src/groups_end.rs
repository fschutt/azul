//! The day on which a project ends.
//!
//! From this day on only the owners of the project are in it. For everybody else, guests too, it is as if their membership had ended: no list of the
//! project has them, no place that is for this project alone lets them in, and an admin of the project changes nothing in it any more. *Example:*
//! "Release 2.0" ends on 5 April. On 4 April Emil still opens its files. On 5 April only Clara does, whose project it is. She moves the day to
//! 30 April, and Emil opens them again.
//!
//! Nothing is deleted. What somebody may do without the project stays: another group they are in, a role in the workspace.
//!
//! The people who can move the day hear of it a week before it comes ([`Workspace::ends_to_tell`]).

use crate::{
    admin_model::{Id, Workspace},
    groups::{Group, GroupAction, GroupCtx, GroupKind, GroupRole, Groups, MemberView, Membership},
};

/// So many days before a project ends its owners are told, and as many days after it they still read that it did.
pub const TOLD_DAYS: u32 = 7;

/// Whether the day of a project comes or has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndStands {
    /// The day comes. Until then everybody is in.
    Coming,
    /// The day was there: only the owners are in.
    Passed,
}

/// The end of a project that somebody has to hear of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndToTell {
    pub group: Id,
    pub day: u32,
    pub stands: EndStands,
    /// So many people lose the access on that day, or have lost it.
    pub people: usize,
}

impl Group {
    /// Whether this is a project whose day has come.
    #[must_use]
    pub fn is_over(&self, today: u32) -> bool {
        self.kind == GroupKind::Project && self.ends_on.is_some_and(|end| end <= today)
    }
}

impl Membership {
    /// Whether it counts on `today`: it has not ended itself, and `group`, the group that it names, has not ended for this person.
    #[must_use]
    pub fn counts_in(&self, group: Option<&Group>, today: u32) -> bool {
        self.counts_on(today) && (self.role == GroupRole::Owner || !group.is_some_and(|group| group.is_over(today)))
    }
}

impl Groups {
    /// Whether a membership counts on `today` ([`Membership::counts_in`]).
    #[must_use]
    pub fn counts(&self, one: &Membership, today: u32) -> bool {
        one.counts_in(self.get(&one.group), today)
    }

    /// The memberships of a group that nothing but the end of the project keeps from counting. A later day gives these people the access back.
    #[must_use]
    pub fn held_out(&self, group: &str, today: u32) -> Vec<&Membership> {
        self.memberships.iter().filter(|one| one.group == group && one.counts_on(today) && !self.counts(one, today)).collect()
    }
}

impl Workspace {
    /// The people of a project who have no access any more because it ended, for the list on the screen: whoever moves the day sees whom it lets in.
    #[must_use]
    pub fn held_out_of(&self, group: &str, today: u32) -> Vec<MemberView> {
        self.groups
            .held_out(group, today)
            .into_iter()
            .filter(|one| self.person(&one.person).is_some())
            .map(|one| MemberView { person: one.person.clone(), role: one.role, expires_on: one.expires_on, added_by: one.added_by.clone(), added_on: one.added_on, via: None })
            .collect()
    }

    /// The projects whose end is near, or was a few days ago, for the person who acts. The owners of a project hear of it. When it has none, everybody
    /// hears of it who can move the day.
    ///
    /// Nobody hears of a project in which there is nobody but its owners: its end changes nothing.
    #[must_use]
    pub fn ends_to_tell(&self, c: &GroupCtx<'_>) -> Vec<EndToTell> {
        let me = self.key_of(c.actor);
        let of_project = |group: &Group| {
            let day = group.ends_on.filter(|_| group.kind == GroupKind::Project)?;
            let stands = if group.is_over(c.today) { EndStands::Passed } else { EndStands::Coming };
            let people = match stands {
                EndStands::Coming if day - c.today <= TOLD_DAYS => self.groups.direct_members(&group.id, c.today).iter().filter(|one| one.role != GroupRole::Owner).count(),
                EndStands::Passed if c.today - day < TOLD_DAYS => self.groups.held_out(&group.id, c.today).len(),
                EndStands::Coming | EndStands::Passed => 0,
            };
            (people > 0 && self.hears_of_its_end(c, &me, &group.id)).then(|| EndToTell { group: group.id.clone(), day, stands, people })
        };
        self.groups.groups.iter().filter_map(of_project).collect()
    }

    fn hears_of_its_end(&self, c: &GroupCtx<'_>, me: &str, project: &str) -> bool {
        let members = self.groups.direct_members(project, c.today);
        let mut owners = members.iter().filter(|one| one.role == GroupRole::Owner && self.person(&one.person).is_some()).peekable();
        if owners.peek().is_some() {
            return owners.any(|one| one.person == me);
        }
        self.can(c, GroupAction::EndProject, Some(project)).is_ok()
    }
}
