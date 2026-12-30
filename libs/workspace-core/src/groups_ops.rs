//! The commands that change groups: make, rename, move, archive, delete, put people in and take
//! them out, set what a group makes stricter, and offboard a person.
//!
//! Every command checks who acts ([`GroupCtx::actor`]) first, then the shape of the tree, then the
//! caps, and changes nothing when it refuses. A refusal is [`Words`]. A name that was cut to its
//! cap comes back as a note. Every change raises `rev` by one.
//!
//! Each command is one op of the team log, so the saved model can be imported into one later:
//! `create_group` is `group_create`, `add_member`, `set_member_role` and `remove_member` are
//! `group_member`, `move_group` is `group_move`, `set_group_policy` is `policy_set` on a group.
//! Rename, archive and the roles per group are new ops there.

use crate::{
    admin_model::{Added, Id, Role, Workspace},
    group_policy::{PolicyField, PolicyPatch, POLICY_FIELDS},
    groups::{GroupAction, GroupCtx, GroupKind, GroupRole, GroupState, Group, Membership, EVERYONE_ID, MAX_EXPIRY_DAYS},
    limits::cap_text,
    words::{Outcome, Words},
};

/// Who may put a person who belongs to another part of the company into a group.
///
/// This is the one rule the owner may flip. It only matters when the person who adds is not an
/// admin or owner of the whole workspace, but of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossDepartmentAdd {
    /// The first reading of the table: in every group, a group admin adds only people who are in
    /// no group yet or in a group of its own part.
    Never,
    /// That rule for departments only. A team or a project takes any person.
    OnlyForDepartments,
    /// No rule: a group admin adds any person to the groups it administers.
    Free,
}

/// The rule that holds now. Change it here and nowhere else.
pub const CROSS_DEPARTMENT_ADD: CrossDepartmentAdd = CrossDepartmentAdd::OnlyForDepartments;

/// What leaving changes in the lists of the groups. What it takes away at the systems is the plan of
/// [`crate::access`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OffboardPlan {
    /// The person's id.
    pub person: String,
    /// The groups they were put into.
    pub left: Vec<Id>,
    /// The groups where they are the only owner and who takes over: an owner of a group above, or
    /// `None` when the admins of the workspace take over.
    pub handed_over: Vec<(Id, Option<String>)>,
    /// The groups whose keys change: those they were in, the groups above them, and "everyone".
    pub rekey: Vec<Id>,
}

fn limit(key: &str, max: usize) -> Words {
    Words::new(key).arg("max", max)
}

fn lower(text: &str) -> String {
    text.trim().to_lowercase()
}

impl Workspace {
    fn group_or_unknown(&self, id: &str) -> Outcome<&Group> {
        self.groups.get(id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))
    }

    /// A group that can be changed: it exists and is not "everyone".
    fn editable_group(&self, id: &str) -> Outcome<&Group> {
        let found = self.group_or_unknown(id)?;
        if found.kind == GroupKind::Everyone {
            return Err(Words::new("azworkspace-groups-everyone-fixed"));
        }
        Ok(found)
    }

    fn name_taken(&self, parent: Option<&str>, name: &str, except: Option<&str>) -> bool {
        let wanted = lower(name);
        self.groups.groups.iter().any(|g| g.parent.as_deref() == parent && Some(g.id.as_str()) != except && g.kind != GroupKind::Everyone && lower(&g.name) == wanted)
    }

    fn clean_name(&self, name: &str, c: &GroupCtx<'_>) -> Outcome<(String, Option<Words>)> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(Words::new("azworkspace-groups-name-empty"));
        }
        Ok(cap_text(trimmed, c.limits.name_chars, "azworkspace-limit-name"))
    }

    fn check_day(c: &GroupCtx<'_>, day: u32) -> Outcome<()> {
        if day <= c.today {
            return Err(Words::new("azworkspace-groups-date-past"));
        }
        if day > c.today.saturating_add(MAX_EXPIRY_DAYS) {
            return Err(Words::new("azworkspace-groups-date-far").arg("days", MAX_EXPIRY_DAYS));
        }
        Ok(())
    }

    /// Makes a group inside `parent`, or on the top level when `parent` is `None`.
    ///
    /// # Errors
    ///
    /// The actor may not (`azworkspace-groups-not-allowed`); the kind is "everyone"
    /// (`-everyone-fixed`); the parent is unknown, archived (`-archived`) or does not take this kind
    /// (`-parent-kind`); the tree would be too deep (`-limit-depth`) or there are too many groups
    /// (`-limit-groups`); the name is empty (`-name-empty`) or a sibling has it (`-name-taken`).
    pub fn create_group(&mut self, c: &GroupCtx<'_>, name: &str, kind: GroupKind, parent: Option<&str>) -> Outcome<Added> {
        if kind == GroupKind::Everyone {
            return Err(Words::new("azworkspace-groups-everyone-fixed"));
        }
        self.can(c, GroupAction::CreateGroup, parent)?;
        if self.groups.groups.len() >= c.limits.groups {
            return Err(limit("azworkspace-groups-limit-groups", c.limits.groups));
        }
        let depth = match parent {
            Some(p) => {
                let above = self.group_or_unknown(p)?;
                if above.state == GroupState::Archived {
                    return Err(Words::new("azworkspace-groups-archived"));
                }
                if !kind.fits_in(above.kind) {
                    return Err(Words::new("azworkspace-groups-parent-kind"));
                }
                self.groups.depth_of(p).map_or(c.limits.group_depth + 1, |d| d + 1)
            }
            None => 0,
        };
        if depth > c.limits.group_depth {
            return Err(limit("azworkspace-groups-limit-depth", c.limits.group_depth));
        }
        let (name, cut) = self.clean_name(name, c)?;
        if self.name_taken(parent, &name, None) {
            return Err(Words::new("azworkspace-groups-name-taken").arg("name", &name));
        }
        let id = self.groups.next_id();
        self.groups.groups.push(Group { id: id.clone(), parent: parent.map(str::to_string), name, kind, state: GroupState::Active, ends_on: None, policy: PolicyPatch::default() });
        self.groups.rev += 1;
        Ok(Added { id, notes: cut.into_iter().collect() })
    }

    /// Renames a group.
    ///
    /// # Errors
    ///
    /// As [`Workspace::create_group`] for the name; "everyone" cannot be renamed.
    pub fn rename_group(&mut self, c: &GroupCtx<'_>, id: &str, name: &str) -> Outcome<Vec<Words>> {
        let parent = self.editable_group(id)?.parent.clone();
        self.can(c, GroupAction::RenameGroup, Some(id))?;
        let (name, cut) = self.clean_name(name, c)?;
        if self.name_taken(parent.as_deref(), &name, Some(id)) {
            return Err(Words::new("azworkspace-groups-name-taken").arg("name", &name));
        }
        if let Some(at) = self.groups.index_of(id) {
            if self.groups.groups[at].name != name {
                self.groups.groups[at].name = name;
                self.groups.rev += 1;
            }
        }
        Ok(cut.into_iter().collect())
    }

    /// The rules that would get looser for some group of the subtree of `id` if it sat under
    /// `new_parent`, as the groups and the fields. It changes nothing: the move sheet shows it before
    /// the move, and [`Workspace::move_group`] notes or refuses by the same list. Empty for a group
    /// that does not exist and for a move that only makes rules stricter.
    #[must_use]
    pub fn loosened_by_move(&self, id: &str, new_parent: Option<&str>) -> Vec<(Id, PolicyField)> {
        let mut trial = self.groups.clone();
        if let Some(at) = trial.index_of(id) {
            trial.groups[at].parent = new_parent.map(str::to_string);
        }
        let mut found = Vec::new();
        let mut subtree: Vec<Id> = vec![id.to_string()];
        subtree.extend(self.groups.descendants(id).iter().map(|g| g.id.clone()));
        for group in subtree {
            let (Some(before), Some(after)) = (self.groups.effective_policy(&group), trial.effective_policy(&group)) else { continue };
            for field in POLICY_FIELDS.iter().copied() {
                if !field.at_least_as_strict(&before.policy, &after.policy) {
                    found.push((group.clone(), field));
                }
            }
        }
        found
    }

    /// Moves a group, with everything in it, under another group (`None`: to the top level).
    ///
    /// # Errors
    ///
    /// The actor may not act on both groups; the group would sit in itself (`-cycle`); the new
    /// parent is archived, or does not take this kind (`-parent-kind`); the tree would be too deep
    /// (`-limit-depth`); a sibling has the name (`-name-taken`); the move would make the rules of a
    /// group below looser and the actor is not an admin of the whole workspace (`-move-loosens`).
    pub fn move_group(&mut self, c: &GroupCtx<'_>, id: &str, new_parent: Option<&str>) -> Outcome<Vec<Words>> {
        let moving = self.editable_group(id)?.clone();
        self.can(c, GroupAction::MoveGroup, Some(id))?;
        self.can(c, GroupAction::MoveGroup, new_parent)?;
        if moving.parent.as_deref() == new_parent {
            return Ok(Vec::new());
        }
        let mut base_depth = 0usize;
        if let Some(p) = new_parent {
            let above = self.group_or_unknown(p)?;
            if self.groups.is_in_subtree(p, id) {
                return Err(Words::new("azworkspace-groups-cycle"));
            }
            if above.state == GroupState::Archived {
                return Err(Words::new("azworkspace-groups-archived"));
            }
            if !moving.kind.fits_in(above.kind) {
                return Err(Words::new("azworkspace-groups-parent-kind"));
            }
            base_depth = self.groups.depth_of(p).map_or(c.limits.group_depth + 1, |d| d + 1);
        }
        if base_depth + self.groups.height_below(id) > c.limits.group_depth {
            return Err(limit("azworkspace-groups-limit-depth", c.limits.group_depth));
        }
        if self.name_taken(new_parent, &moving.name, Some(id)) {
            return Err(Words::new("azworkspace-groups-name-taken").arg("name", &moving.name));
        }
        let loosened = self.loosened_by_move(id, new_parent);
        let whole_workspace = self.acting_role(c.actor).is_some_and(|role| role >= Role::Admin);
        if !loosened.is_empty() && !whole_workspace {
            return Err(Words::new("azworkspace-groups-move-loosens"));
        }
        let mut notes = Vec::new();
        if !loosened.is_empty() {
            notes.push(Words::new("azworkspace-groups-move-loosened").arg("count", loosened.len()));
        }
        if let Some(at) = self.groups.index_of(id) {
            self.groups.groups[at].parent = new_parent.map(str::to_string);
            self.groups.rev += 1;
        }
        Ok(notes)
    }

    /// Archives a group, or brings it back. An archived group takes no new member. A project keeps its end day: one that is over stays over.
    ///
    /// # Errors
    ///
    /// The actor may not; "everyone" cannot be archived.
    pub fn set_group_state(&mut self, c: &GroupCtx<'_>, id: &str, state: GroupState) -> Outcome<()> {
        self.editable_group(id)?;
        self.can(c, GroupAction::ArchiveGroup, Some(id))?;
        if let Some(at) = self.groups.index_of(id) {
            if self.groups.groups[at].state != state {
                self.groups.groups[at].state = state;
                self.groups.rev += 1;
            }
        }
        Ok(())
    }

    /// Deletes a group that has no group in it and no person in it.
    ///
    /// # Errors
    ///
    /// The actor may not; the group is not empty (`azworkspace-groups-not-empty`).
    pub fn delete_group(&mut self, c: &GroupCtx<'_>, id: &str) -> Outcome<()> {
        self.editable_group(id)?;
        self.can(c, GroupAction::DeleteGroup, Some(id))?;
        let busy = !self.groups.children(id).is_empty() || self.groups.memberships.iter().any(|m| m.group == id);
        if busy {
            return Err(Words::new("azworkspace-groups-not-empty"));
        }
        self.groups.groups.retain(|g| g.id != id);
        // a place that was for this group only is for everybody again, as the screen says
        self.access.bindings.retain(|b| b.group != id);
        self.groups.rev += 1;
        Ok(())
    }

    /// Sets the day a project ends, or takes it away (`None`). A project that is over gives the access back with a later day ([`crate::groups_end`]).
    ///
    /// # Errors
    ///
    /// The group is not a project (`azworkspace-groups-project-only`); the day is not in the future
    /// (`-date-past`) or too far (`-date-far`); the actor is no owner of the project, of a group above it or of the workspace, and no admin
    /// of the workspace.
    pub fn set_project_end(&mut self, c: &GroupCtx<'_>, id: &str, end: Option<u32>) -> Outcome<()> {
        if self.editable_group(id)?.kind != GroupKind::Project {
            return Err(Words::new("azworkspace-groups-project-only"));
        }
        self.can(c, GroupAction::EndProject, Some(id))?;
        if let Some(day) = end {
            Workspace::check_day(c, day)?;
        }
        if let Some(at) = self.groups.index_of(id) {
            self.groups.groups[at].ends_on = end;
            self.groups.rev += 1;
        }
        Ok(())
    }

    /// Whether the person belongs to no group yet, or to a group of the parts the actor
    /// administers: the old rule for who a group admin may add.
    fn within_scope_of(&self, actor: &str, person: &str, today: u32) -> bool {
        let theirs = self.groups.direct_groups(person, today);
        if theirs.is_empty() {
            return true;
        }
        let scope = self.administers(actor, today);
        theirs.iter().any(|m| scope.iter().any(|root| self.groups.is_in_subtree(&m.group, root)))
    }

    fn count_admins(&self, group: &str, except: Option<&str>) -> usize {
        self.groups.memberships.iter().filter(|m| m.group == group && m.role >= GroupRole::Admin && Some(m.person.as_str()) != except).count()
    }

    /// Puts a person into a group with a role and an optional end day. A person who is in already
    /// gets the new role and end day.
    ///
    /// # Errors
    ///
    /// The actor may not (naming an admin or owner needs an owner of the group); the group is
    /// "everyone" (`-everyone-implied`) or archived (`-archived`); it is a project that is over and the person is new in it
    /// (`-project-over`); the person is unknown; a guest
    /// and the group is no project (`-guest-only-projects`); the person is of another part and the
    /// rule says no (`-other-part`); the day is not in the future (`-date-past`) or too far
    /// (`-date-far`); a cap is hit (`-limit-members`, `-limit-person`, `-limit-total`,
    /// `-limit-admins`).
    pub fn add_member(&mut self, c: &GroupCtx<'_>, group: &str, person: &str, role: GroupRole, expires_on: Option<u32>) -> Outcome<()> {
        let found = self.group_or_unknown(group)?;
        if found.kind == GroupKind::Everyone {
            return Err(Words::new("azworkspace-groups-everyone-implied"));
        }
        if found.state == GroupState::Archived {
            return Err(Words::new("azworkspace-groups-archived"));
        }
        let (kind, is_over) = (found.kind, found.is_over(c.today));
        let who = self.person(person).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", person))?;
        let id = who.id.clone();
        let guest = who.role == Role::Guest;
        let existing = self.groups.membership(group, &id).cloned();
        let touches_power = role >= GroupRole::Admin || existing.as_ref().is_some_and(|m| m.role >= GroupRole::Admin);
        self.can(c, if touches_power { GroupAction::SetMemberRole } else { GroupAction::AddMember }, Some(group))?;
        if guest && kind != GroupKind::Project {
            return Err(Words::new("azworkspace-groups-guest-only-projects"));
        }
        // they would be in the list and get no access
        if is_over && existing.is_none() {
            return Err(Words::new("azworkspace-groups-project-over"));
        }
        let acting_for_whole_workspace = self.acting_role(c.actor).is_some_and(|role| role >= Role::Admin);
        let rule_applies = match CROSS_DEPARTMENT_ADD {
            CrossDepartmentAdd::Never => true,
            CrossDepartmentAdd::OnlyForDepartments => kind == GroupKind::Department,
            CrossDepartmentAdd::Free => false,
        };
        if existing.is_none() && rule_applies && !acting_for_whole_workspace && !self.within_scope_of(c.actor, &id, c.today) {
            return Err(Words::new("azworkspace-groups-other-part"));
        }
        if let Some(day) = expires_on {
            Workspace::check_day(c, day)?;
        }
        if existing.is_none() {
            if self.groups.direct_members(group, c.today).len() >= c.limits.users {
                return Err(limit("azworkspace-groups-limit-members", c.limits.users));
            }
            if self.groups.direct_groups(&id, c.today).len() >= c.limits.groups_per_person {
                return Err(limit("azworkspace-groups-limit-person", c.limits.groups_per_person));
            }
            if self.groups.memberships.len() >= c.limits.memberships {
                return Err(limit("azworkspace-groups-limit-total", c.limits.memberships));
            }
        }
        if role >= GroupRole::Admin && self.count_admins(group, Some(&id)) >= c.limits.group_admins {
            return Err(limit("azworkspace-groups-limit-admins", c.limits.group_admins));
        }
        let actor = self.person(c.actor).map(|p| p.id.clone()).unwrap_or_default();
        match existing {
            Some(_) => {
                if let Some(m) = self.groups.memberships.iter_mut().find(|m| m.group == group && m.person == id) {
                    m.role = role;
                    m.expires_on = expires_on;
                }
            }
            None => self.groups.memberships.push(Membership { group: group.to_string(), person: id, role, added_by: actor, added_on: c.today, expires_on }),
        }
        self.groups.rev += 1;
        Ok(())
    }

    /// Changes the role of a person who is in the group.
    ///
    /// # Errors
    ///
    /// The person is not in the group (`azworkspace-groups-not-member`); as [`Workspace::add_member`].
    pub fn set_member_role(&mut self, c: &GroupCtx<'_>, group: &str, person: &str, role: GroupRole) -> Outcome<()> {
        let id = self.person(person).map(|found| found.id.clone()).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", person))?;
        let existing = self.groups.membership(group, &id).cloned().ok_or_else(|| Words::new("azworkspace-groups-not-member"))?;
        self.add_member(c, group, &id, role, existing.expires_on)
    }

    /// Sets the end day of a person's membership, or takes it away (`None`).
    ///
    /// # Errors
    ///
    /// The person is not in the group; the day is not in the future or too far; the actor may not.
    pub fn set_member_expiry(&mut self, c: &GroupCtx<'_>, group: &str, person: &str, expires_on: Option<u32>) -> Outcome<()> {
        let id = self.person(person).map(|found| found.id.clone()).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", person))?;
        let existing = self.groups.membership(group, &id).cloned().ok_or_else(|| Words::new("azworkspace-groups-not-member"))?;
        self.add_member(c, group, &id, existing.role, expires_on)
    }

    /// Turns on or off that a guest counts for the groups above the ones it was put into. A
    /// guest who is in a project then is, or is not, in the team and the department that hold it.
    ///
    /// # Errors
    ///
    /// The actor is no owner of the workspace (`azworkspace-groups-not-allowed`) or is unknown.
    pub fn set_guest_membership_goes_up(&mut self, c: &GroupCtx<'_>, up: bool) -> Outcome<()> {
        let role = self.acting_role(c.actor).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", c.actor))?;
        if role != Role::Owner {
            return Err(Words::new("azworkspace-groups-not-allowed"));
        }
        if self.groups.guest_membership_goes_up != up {
            self.groups.guest_membership_goes_up = up;
            self.groups.rev += 1;
        }
        Ok(())
    }

    /// Takes a person out of a group. Taking out an admin or an owner needs an owner.
    ///
    /// # Errors
    ///
    /// The person is not in the group (`azworkspace-groups-not-member`); the actor may not.
    pub fn remove_member(&mut self, c: &GroupCtx<'_>, group: &str, person: &str) -> Outcome<()> {
        self.group_or_unknown(group)?;
        let person = &self.key_of(person);
        let existing = self.groups.membership(group, person).cloned().ok_or_else(|| Words::new("azworkspace-groups-not-member"))?;
        self.can(c, if existing.role >= GroupRole::Admin { GroupAction::SetMemberRole } else { GroupAction::RemoveMember }, Some(group))?;
        self.groups.memberships.retain(|m| !(m.group == group && m.person == *person));
        self.groups.rev += 1;
        Ok(())
    }

    /// The rules in `patch` that are looser than what the group would inherit. Empty when the
    /// patch only makes things stricter: the screen marks these fields.
    #[must_use]
    pub fn loosening_fields(&self, group: &str, patch: &PolicyPatch) -> Vec<PolicyField> {
        let inherited = match self.groups.get(group).and_then(|g| g.parent.as_deref()) {
            Some(parent) => self.groups.effective_policy(parent).map(|e| e.policy),
            None => Some(self.groups.account_policy.clone()),
        };
        inherited.map(|p| patch.loosens(&p)).unwrap_or_default()
    }

    /// Sets what a group makes stricter. An empty patch takes the group's own rules away. The notes
    /// name the groups below whose own rules are now held back by this one.
    ///
    /// # Errors
    ///
    /// The group is "everyone" (`-everyone-fixed`); the actor may not; a value is out of range
    /// (`azworkspace-groups-policy-range`); a rule would be looser than what the group inherits
    /// (`azworkspace-groups-policy-loosens`).
    pub fn set_group_policy(&mut self, c: &GroupCtx<'_>, group: &str, patch: PolicyPatch) -> Outcome<Vec<Words>> {
        self.editable_group(group)?;
        self.can(c, GroupAction::SetPolicy, Some(group))?;
        patch.check_range()?;
        if !self.loosening_fields(group, &patch).is_empty() {
            return Err(Words::new("azworkspace-groups-policy-loosens"));
        }
        let held = |ws: &Workspace| -> Vec<(Id, PolicyField)> {
            let mut out = Vec::new();
            for below in ws.groups.descendants(group) {
                if let Some(eff) = ws.groups.effective_policy(&below.id) {
                    out.extend(eff.rows.iter().filter(|r| r.held_back).map(|r| (below.id.clone(), r.field)));
                }
            }
            out
        };
        let before = held(self);
        if let Some(at) = self.groups.index_of(group) {
            self.groups.groups[at].policy = patch;
            self.groups.rev += 1;
        }
        let mut notes = Vec::new();
        for (id, _) in held(self).into_iter().filter(|h| !before.contains(h)) {
            let name = self.groups.get(&id).map(|g| g.name.clone()).unwrap_or_default();
            if !notes.iter().any(|n: &Words| n.get("name") == Some(name.as_str())) {
                notes.push(Words::new("azworkspace-groups-policy-held").arg("name", name));
            }
        }
        Ok(notes)
    }

    /// What offboarding a person does to the groups, in order, without doing it.
    ///
    /// # Errors
    ///
    /// The person is unknown.
    pub fn offboard_plan(&self, person: &str, today: u32) -> Outcome<OffboardPlan> {
        let person = self.person(person).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", person))?;
        let me = person.id.clone();
        let guest = person.role == Role::Guest;
        let direct = self.groups.direct_groups(&me, today);
        let left: Vec<Id> = direct.iter().map(|m| m.group.clone()).collect();
        let mut rekey: Vec<Id> = Vec::new();
        // a guest that stays in its groups could read no group above them, so none is re-keyed for it
        let climbs = self.membership_climbs(person);
        for start in &left {
            let reached = if climbs { self.groups.path_from_top(start) } else { self.groups.get(start).into_iter().collect() };
            for g in reached {
                if !rekey.contains(&g.id) {
                    rekey.push(g.id.clone());
                }
            }
        }
        if !guest {
            rekey.push(EVERYONE_ID.to_string());
        }
        let mut handed_over: Vec<(Id, Option<String>)> = Vec::new();
        for m in direct.iter().filter(|m| m.role == GroupRole::Owner) {
            let others = self.groups.direct_members(&m.group, today).iter().any(|o| o.role == GroupRole::Owner && o.person != me);
            if others {
                continue;
            }
            let mut path = self.groups.path_from_top(&m.group);
            path.reverse();
            let next = path.iter().skip(1).find_map(|above| self.groups.direct_members(&above.id, today).into_iter().find(|o| o.role == GroupRole::Owner && o.person != me).map(|o| o.person.clone()));
            handed_over.push((m.group.clone(), next));
        }
        Ok(OffboardPlan { person: me, left, handed_over, rekey })
    }

    /// Offboards a person: out of every group, their groups handed over, then removed from the
    /// workspace. Nothing changes when it is refused. The key changes in the plan are work for an
    /// admin's device and are not done here.
    ///
    /// # Errors
    ///
    /// The actor is not an admin or owner of the workspace; the person is unknown; the person is
    /// the last owner (`azworkspace-model-last-owner`).
    pub fn offboard_person(&mut self, c: &GroupCtx<'_>, person: &str) -> Outcome<OffboardPlan> {
        self.can(c, GroupAction::SetMemberRole, None)?;
        let plan = self.offboard_plan(person, c.today)?;
        let saved = self.groups.clone();
        for (group, to) in &plan.handed_over {
            if let Some(to) = to {
                self.groups.memberships.retain(|m| !(m.group == *group && m.person == *to));
                let actor = self.person(c.actor).map(|found| found.id.clone()).unwrap_or_default();
                self.groups.memberships.push(Membership { group: group.clone(), person: to.clone(), role: GroupRole::Owner, added_by: actor, added_on: c.today, expires_on: None });
            }
        }
        self.groups.memberships.retain(|m| m.person != plan.person);
        self.groups.rev += 1;
        if let Err(words) = self.remove_person(&plan.person) {
            self.groups = saved;
            return Err(words);
        }
        Ok(plan)
    }
}

/// The sample workspace of the screenshots with people and groups in it: five people (an owner, three
/// members, one guest), the department Engineering with the team Docs team and the project Release
/// 2.0 inside it, the department Sales with the team EMEA, one archived project, a few stricter
/// rules, one of them held back. Documentation addresses only. The day is fixed, so the pictures
/// do not move.
#[must_use]
pub fn sample_with_groups() -> Workspace {
    let mut ws = crate::admin_model::sample();
    let limits = crate::limits::Limits::default();
    let today = crate::groups::day_of(1_800_000_000);
    let domain = ws.domains.first().map(|d| d.name.clone()).unwrap_or_default();
    for (name, local, role) in [("Clara Example", "clara", Role::Member), ("Dora Example", "dora", Role::Member), ("Emil Partner", "emil", Role::Guest)] {
        // drop: the sample is fixed, and the tests of the groups see who is missing
        let _ = ws.add_person_with_mail(name, local, &domain, role, &limits);
    }
    let named = |ws: &Workspace, local: &str| ws.key_of(&format!("{local}@{domain}"));
    let [anna, ben, clara, dora, emil] = ["anna", "ben", "clara", "dora", "emil"].map(|local| named(&ws, local));
    let c = GroupCtx { actor: &anna, today, limits: &limits };
    let id = |added: Outcome<Added>| added.map(|a| a.id).unwrap_or_default();
    let eng = id(ws.create_group(&c, "Engineering", GroupKind::Department, None));
    let docs = id(ws.create_group(&c, "Docs team", GroupKind::Team, Some(&eng)));
    let rel = id(ws.create_group(&c, "Release 2.0", GroupKind::Project, Some(&docs)));
    let sales = id(ws.create_group(&c, "Sales", GroupKind::Department, None));
    let emea = id(ws.create_group(&c, "EMEA", GroupKind::Team, Some(&sales)));
    let pilot = id(ws.create_group(&c, "Old pilot", GroupKind::Project, None));
    let _ = ws.set_project_end(&c, &rel, Some(today + 80));
    let members = [
        (&eng, &anna, GroupRole::Owner, None),
        (&eng, &ben, GroupRole::Admin, None),
        (&docs, &clara, GroupRole::Member, None),
        (&docs, &ben, GroupRole::Member, None),
        (&rel, &clara, GroupRole::Admin, None),
        (&rel, &emil, GroupRole::Member, Some(today + 54)),
        (&sales, &dora, GroupRole::Owner, None),
        (&emea, &dora, GroupRole::Member, None),
    ];
    for (group, person, role, until) in members {
        // drop: the sample is fixed, and the tests of the groups see who is missing
        let _ = ws.add_member(&c, group, person, role, until);
    }
    let _ = ws.set_group_policy(&c, &docs, PolicyPatch { max_devices: Some(8), ..PolicyPatch::default() });
    let _ = ws.set_group_policy(&c, &eng, PolicyPatch { max_devices: Some(5), sso_required: Some(true), ..PolicyPatch::default() });
    let _ = ws.set_group_state(&c, &pilot, GroupState::Archived);
    ws
}
