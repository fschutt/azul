//! The groups a member is in, directly or through nesting, as the team log says them: the list a member
//! assertion carries, the answer to "is this member in this group", and the flat member list of a group.
//!
//! The rules (planning/architecture.md section 5.11 "Member assertion" and section 7.2):
//! - A member of a group is a member of every group above it. A membership counts until the stamp its
//!   `group_role` entry gives, and in a project that has an end day no longer than until that day. From
//!   then on it is gone. The owner of the project stays in.
//! - The everyone group holds every active person who is not a guest, without a row for each of them.
//! - A member who is not active is in no group.
//! - An assertion lists at most [`ASSERTION_GROUPS_MAX`] ids, sorted. When there are more, the direct groups
//!   and the nearest groups above them stay. A service that gets exactly that many ids does not take the
//!   list for complete: it asks the `member_get` verb for a group that is not in it.
//!
//! Everything here reads the state. Nothing is stored and nothing is hashed.

use std::collections::{BTreeMap, BTreeSet};

use azlin_policy::{clamp, Policy};
use azlin_seams::{GroupId, MemberId, MemberKind, Stamp};

use crate::members::{Member, MemberState};
use crate::ops::GroupKind;
use crate::roles::Role;
use crate::state::{TeamState, MAX_GROUP_DEPTH};

/// The most group ids a member assertion lists (planning/architecture.md section 5.11: "at most 128").
/// The contract of the assertion allows 256; the issuer stays at half of it.
pub const ASSERTION_GROUPS_MAX: usize = 128;

/// Whether a guest, who is a direct member of a project, counts as a member of the groups above the
/// project. The plan says membership goes up and names no exception, so it does. The owner may flip it:
/// `false` keeps a guest in the groups it was put into and nowhere else. It is the one place that says so.
pub const GUEST_MEMBERSHIP_GOES_UP: bool = true;

/// The groups an assertion lists for one member, and whether the list is cut.
///
/// Implements planning/architecture.md section 5.11 (the assertion's groups).
///
/// Caller: the member assertion's issuer (the registry glue).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssertionGroups {
    /// The ids, sorted, without repeats, at most [`ASSERTION_GROUPS_MAX`].
    pub ids: Vec<GroupId>,
    /// Whether groups were left out. When `true`, `ids` has exactly [`ASSERTION_GROUPS_MAX`] entries.
    pub cut: bool,
}

/// Whether a member is in the everyone group: an active person who is no guest.
pub(crate) fn counts_for_everyone(kind: MemberKind, state: MemberState, role: Role) -> bool {
    kind == MemberKind::Person && state == MemberState::Active && role != Role::Guest
}

/// Whether the groups above its own count for a member with this role.
pub(crate) fn goes_up(role: Role) -> bool {
    GUEST_MEMBERSHIP_GOES_UP || role != Role::Guest
}

/// These groups and, when `goes_up`, all groups above them, each with its distance: 0 for one of `direct`, 1
/// for the group above it, and so on. The nearest way counts.
pub(crate) fn upwards(
    direct: impl IntoIterator<Item = GroupId>,
    goes_up: bool,
    parent: impl Fn(&GroupId) -> Option<GroupId>,
) -> BTreeMap<GroupId, usize> {
    let mut ranked: BTreeMap<GroupId, usize> = BTreeMap::new();
    for start in direct {
        let mut at = start;
        for rank in 0..=MAX_GROUP_DEPTH {
            let held = ranked.entry(at).or_insert(rank);
            *held = rank.min(*held);
            match parent(&at) {
                Some(above) if goes_up => at = above,
                Some(_) | None => break,
            }
        }
    }
    ranked
}

impl TeamState {
    /// The everyone group, when an owner or an admin has made one.
    ///
    /// Implements planning/architecture.md section 5.3 (`reg_group`: an account has at most one).
    ///
    /// Caller: `effective_groups`, `expand_group`, the directory glue.
    pub fn everyone_group(&self) -> Option<GroupId> {
        self.groups()
            .facts_iter()
            .find(|(_, facts)| facts.kind == GroupKind::Everyone)
            .map(|(id, _)| *id)
    }

    /// Every group the member is in at `now`, with its distance: 0 for a group the member is a direct member
    /// of (and for the everyone group), 1 for the group above it, and so on. Empty for a member that is
    /// unknown or not active.
    fn ranked_groups(&self, id: &MemberId, now: Stamp) -> BTreeMap<GroupId, usize> {
        let Some(member) = self.member(id) else {
            return BTreeMap::new();
        };
        if member.state != MemberState::Active {
            return BTreeMap::new();
        }
        self.ranked_rows(member, now)
    }

    /// The same for a member in any state. A suspended member keeps his places in the groups.
    fn ranked_rows(&self, member: &Member, now: Stamp) -> BTreeMap<GroupId, usize> {
        let id = &member.id;
        let groups = self.groups();
        let direct = groups.groups_of(id).into_iter().flatten().copied();
        let direct = direct.filter(|group| groups.role_in(group, id, now).is_some());
        let mut ranked = upwards(direct, goes_up(member.role), |group| {
            groups.get(group)?.parent
        });
        if counts_for_everyone(member.kind, member.state, member.role) {
            if let Some(everyone) = self.everyone_group() {
                ranked.entry(everyone).or_insert(0);
            }
        }
        ranked
    }

    /// The groups the member is in at `now`, directly or through nesting, sorted by id. Empty for a member
    /// that is unknown or not active.
    ///
    /// Implements planning/architecture.md section 5.11 (the groups of a member) and section 7.2
    /// ("membership goes up").
    ///
    /// Caller: the directory glue (`groups_of`), `assertion_groups`.
    pub fn effective_groups(&self, member: &MemberId, now: Stamp) -> Vec<GroupId> {
        self.ranked_groups(member, now).into_keys().collect()
    }

    /// The rules that hold for a member at `now`: of the account and of every group that he is in, also through
    /// a group above, the strictest value of each rule. For an unknown member they are the rules of the account.
    ///
    /// Example: the account allows ten devices for each person, and the group "finance" two. Bob of "finance"
    /// gets no third one, whatever other groups he is in.
    ///
    /// A member who is suspended keeps the rules of his groups. Otherwise an admin would suspend Bob first, and
    /// then the longer wait that "finance" asks for would not hold for his files.
    ///
    /// Implements planning/architecture.md section 5.10 ("groups inherit and may only tighten").
    ///
    /// Caller: `admit.rs` (the devices of a member, the opening of his files), the glue of the registry.
    pub fn policy_for(&self, member: &MemberId, now: Stamp) -> Policy {
        let account = self.policy().clone();
        let Some(member) = self.member(member) else {
            return account;
        };
        let groups = self.ranked_rows(member, now).into_keys();
        let rules = groups.filter_map(|group| self.effective_policy_of(&group));
        rules.fold(account, |strictest, of_group| clamp(&strictest, &of_group))
    }

    /// Whether the member is in the group at `now`, directly or through nesting.
    ///
    /// Implements planning/architecture.md section 5.11 (the `member_get` verb).
    ///
    /// Caller: the `member_get` verb, the directory glue.
    pub fn is_effective_member(&self, member: &MemberId, group: &GroupId, now: Stamp) -> bool {
        self.ranked_groups(member, now).contains_key(group)
    }

    /// The groups an assertion lists for the member at `now`: the sorted ids, at most
    /// [`ASSERTION_GROUPS_MAX`]. Over the cap, the direct groups and the groups nearest above them stay (ties
    /// by id), and `cut` is `true`.
    ///
    /// Implements planning/architecture.md section 5.11 ("at most 128").
    ///
    /// Caller: the member assertion's issuer (the registry glue).
    pub fn assertion_groups(&self, member: &MemberId, now: Stamp) -> AssertionGroups {
        let ranked = self.ranked_groups(member, now);
        if ranked.len() <= ASSERTION_GROUPS_MAX {
            return AssertionGroups {
                ids: ranked.into_keys().collect(),
                cut: false,
            };
        }
        let mut order: Vec<(usize, GroupId)> =
            ranked.iter().map(|(group, rank)| (*rank, *group)).collect();
        order.sort();
        order.truncate(ASSERTION_GROUPS_MAX);
        let mut ids: Vec<GroupId> = order.into_iter().map(|(_, group)| group).collect();
        ids.sort();
        AssertionGroups { ids, cut: true }
    }

    /// The active members of the group and of every group below it at `now`, sorted, without repeats. For
    /// the everyone group: every active person who is no guest. Empty for a group that does not exist.
    ///
    /// Implements planning/architecture.md section 5.3 (`reg_group_member`) and section 7.2.
    ///
    /// Caller: the directory glue (`expand`).
    pub fn expand_group(&self, group: &GroupId, now: Stamp) -> Vec<MemberId> {
        let groups = self.groups();
        if !groups.contains(group) {
            return Vec::new();
        }
        let mut found: BTreeSet<MemberId> = BTreeSet::new();
        if groups.kind_of(group) == GroupKind::Everyone {
            for member in self.members() {
                if counts_for_everyone(member.kind, member.state, member.role) {
                    found.insert(member.id);
                }
            }
        } else {
            for below in groups.subtree(group) {
                let Some(direct) = groups.members_of(&below) else {
                    continue;
                };
                for id in direct {
                    let live = groups.role_in(&below, id, now).is_some();
                    let Some(member) = self.member(id) else {
                        continue;
                    };
                    // A guest is in the group it was put into, and above it only by the one switch.
                    let stays_below =
                        !GUEST_MEMBERSHIP_GOES_UP && member.role == Role::Guest && below != *group;
                    if live && member.state == MemberState::Active && !stays_below {
                        found.insert(*id);
                    }
                }
            }
        }
        found.into_iter().collect()
    }
}
