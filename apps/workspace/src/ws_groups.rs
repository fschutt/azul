//! People and groups: what the window holds of them while it runs, and what its buttons do.
//!
//! The model is the core crate's (`groups`, `groups_ops`, `group_policy`): this file only decides
//! who acts, which day it is, what is open and what a form holds, and it calls the model's
//! commands. A refusal of the model is words; they go to the notice and the sheet shows them. A
//! command that worked asks for a save.
//!
//! The person who acts is the first owner of the workspace: the app is the owner's tool. A scene
//! may name another actor, so that the buttons that person may not press show as off.

use azul_appkit::l10n::{t, t_args, Arg};
use azworkspace_core::{
    admin_model::{Action, Person, Role},
    group_policy::{Approval, Audit, Policy, PolicyField, PolicyPatch, Sharing},
    groups::{day_of, Group, GroupAction, GroupCtx, GroupKind, GroupRole, GroupState},
    leaving::Leaving,
    words::{Outcome, Words},
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::Effect,
};

/// What lies over the page in the sections of the people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GroupSheet {
    /// One group (a phone shows it as a sheet, a desktop beside the tree).
    Detail { group: String },
    /// One person (the same).
    Person { person: String },
    /// Put a person into a group.
    Add { group: String },
    /// A new group in `parent` (`None`: on the top level), or the new name of `rename`.
    New { parent: Option<String>, rename: Option<String> },
    /// Move a group under another.
    Move { group: String },
    /// The rules that hold for a group: read on a phone, set when `edit`.
    Rules { group: String, edit: bool },
    /// What it takes to remove a person, before it is done.
    Offboard { person: String },
    /// The question before an empty group is deleted for good.
    Delete { group: String },
    /// What a groups file holds and who signed it, before it replaces the groups here.
    Import,
    /// The steps that take one person's access away, and what is still open.
    Access { job: String },
    /// What a change of a group, a role or a rule takes away, before it is made.
    Change,
    /// Whose a key, a machine or a device of a drive is.
    Owner { place: azworkspace_core::access::Place, item: azworkspace_core::access::Ref },
    /// The question before a lost device is closed.
    Lost { person: String, device: String },
    /// Which places are for this group only.
    Places { group: String },
    /// The workspace was shared under the wrong name: to whom it belongs.
    HandOver,
    /// Who took what away from whom, and when.
    Log,
}

/// One value of one rule, as a button of the rules sheet offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RuleValue {
    Devices(u8),
    Hours(u16),
    Approval(Approval),
    Flag(bool),
    Audit(Audit),
    Sharing(Sharing),
}

/// What the buttons of the people sections do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PeopleAct {
    /// Only draws again (the search of the add sheet).
    Refresh,
    OpenPerson(String),
    /// A role of this person was pressed: the change waits for a second press.
    AskRole { person: String, role: Role },
    ConfirmRole,
    CancelRole,
    /// The one who made the workspace is this person: the entry gets the account and the role of the owner.
    IsMe(String),
    /// The entry that has the account of the one who sits here is somebody else's.
    NotMe,
    /// The person picked in the sheet is the right owner of the shared workspace, and the one who sits here goes after the wait.
    HandOver,
    /// Another owner shall go: it can be done after the wait (`azworkspace_core::leaving`).
    AskToLeave(String),
    /// An owner who was asked to go stays: the person here says no, or takes it back.
    LetStay(String),
    OpenGroup(String),
    /// Folds or opens a group of the tree.
    Fold(String),
    /// "Subgroups" of the members list.
    ToggleInside,
    /// Opens a sheet with its form empty.
    Sheet(GroupSheet),
    PickPerson(String),
    /// Opens the add sheet with a member of the group picked, to change their role or end day.
    ChangeMember { group: String, person: String },
    /// A sheet is left: a phone goes back to the group it was opened from.
    Back(Option<String>),
    PickRole(GroupRole),
    /// The membership ends in this many days from today (`None`: no end).
    PickUntil(Option<u32>),
    AddMember(String),
    RemoveMember { group: String, person: String },
    PickKind(GroupKind),
    SaveGroup,
    PickTarget(Option<String>),
    MoveGroup(String),
    Archive { group: String, archive: bool },
    /// The project ends in this many days from today (`None`: no end).
    SetEnd { group: String, days: Option<u32> },
    Rule(PolicyField, Option<RuleValue>),
    ClearRules,
    SaveRules(String),
    Offboard(String),
    /// Deletes an empty group (after the question).
    DeleteGroup(String),
    /// Whether a guest counts for the groups above the project it was put into.
    GuestsUp(bool),
    /// Whether a place is for this group only.
    PlaceOfGroup { place: azworkspace_core::access::Place, group: String, on: bool },
}

/// Whether an act may take access away from somebody: then it is asked about first.
fn may_take_away(act: &PeopleAct) -> bool {
    matches!(
        act,
        PeopleAct::ConfirmRole
            | PeopleAct::NotMe
            | PeopleAct::AddMember(_)
            | PeopleAct::RemoveMember { .. }
            | PeopleAct::MoveGroup(_)
            | PeopleAct::SaveRules(_)
            | PeopleAct::DeleteGroup(_)
            | PeopleAct::GuestsUp(_)
            | PeopleAct::PlaceOfGroup { .. }
    )
}

/// What the people sections have open and what their forms hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GroupsUi {
    /// The group the Groups tab shows.
    pub(crate) group: Option<String>,
    /// The groups of the tree that are folded.
    pub(crate) folded: Vec<String>,
    /// The person the People tab shows.
    pub(crate) person: Option<String>,
    /// The role that was pressed, and the person whose it will be: it waits for the second press. The list can change in between.
    pub(crate) role_ask: Option<(String, Role)>,
    /// The members list holds only the people put into the group itself.
    pub(crate) direct_only: bool,
    /// The person picked in the add sheet.
    pub(crate) pick: Option<String>,
    /// The role chosen in the add sheet (`None`: member).
    pub(crate) role: Option<GroupRole>,
    /// The end of the membership, in days from today.
    pub(crate) until: Option<u32>,
    /// The kind chosen for a new group (`None`: the first that fits).
    pub(crate) kind: Option<GroupKind>,
    /// The place chosen in the move sheet: `Some(None)` is the top level.
    pub(crate) target: Option<Option<String>>,
    /// The rules of the sheet while they are set.
    pub(crate) rules: PolicyPatch,
    /// Today as a day number: `None` reads the clock. The sample pictures fix it.
    pub(crate) today: Option<u32>,
    /// Who acts: `None` is the first owner.
    pub(crate) actor: Option<String>,
    /// The groups file that was read and waits in the import sheet.
    pub(crate) file: Option<azworkspace_core::groups_settings::GroupsFile>,
    /// The card of the groups file asks for another folder.
    pub(crate) folder_open: bool,
}

impl Ws {
    /// Today as a day number.
    pub(crate) fn today(&self) -> u32 {
        self.groups_ui.today.unwrap_or_else(|| day_of(azul_appkit::update::unix_now()))
    }

    /// Whether this run is one for users: it was opened on the folder of a computer, and it asks for the sign-in ([`Ws::open`]). A picture of the login
    /// screen shows the screen and has the sample behind it.
    pub(crate) fn has_sign_in(&self) -> bool {
        self.login.required && self.services.is_real()
    }

    /// Who acts: the person whose account key this computer holds and has proven, by the id; an account that is none of the people by its own
    /// ([`azworkspace_core::admin_model::Workspace::known_as`]). Empty while nobody is signed in, but for an answer to work that was
    /// started before.
    pub(crate) fn actor(&self) -> String {
        if self.has_sign_in() {
            let Some(account) = self.who_works() else { return String::new() };
            // In a workspace that several people have the signed list says who he is, by the key of his member.
            return match &self.team.file {
                Some(_) => self.team_me().map(|(person, _)| if person.is_empty() { self.workspace.known_as(account) } else { person }).unwrap_or_default(),
                None => self.workspace.known_as(account),
            };
        }
        // The samples, the pictures and the tests have no account: the one named, else the first owner, else the first admin, else the maker.
        if let Some(named) = &self.groups_ui.actor {
            return named.clone();
        }
        [Role::Owner, Role::Admin]
            .iter()
            .find_map(|role| self.workspace.people.iter().find(|p| p.role == *role))
            .map_or_else(|| self.workspace.known_as(crate::ws::SAMPLE_ACCOUNT), |person| person.id.clone())
    }

    /// The account that is signed in has a new workspace, which is saved with the first thing that is put into it
    /// ([`azworkspace_core::admin_model::Workspace::claim`]).
    pub(crate) fn claim(&mut self) {
        if self.unreadable.is_none() && self.has_sign_in() {
            if let Some(account) = self.login.signed_in_id().map(str::to_string) {
                self.workspace.claim(&account);
            }
        }
    }

    /// Whether the workspace is one of an earlier version that names no account: whoever is signed in is asked whether it is his ([`Act::Own`]).
    pub(crate) fn is_unowned(&self) -> bool {
        self.has_sign_in() && !self.login.shown() && self.unreadable.is_none() && !self.workspace.is_empty() && !self.workspace.names_an_account()
    }

    /// "Yes, it is mine": the account that is signed in is the one of the owner `person` from now on. It is written into the log.
    pub(crate) fn own(&mut self, person: Option<&str>, out: &mut Vec<Effect>) {
        let account = self.login.signed_in_id().unwrap_or_default().to_string();
        if !self.is_unowned() {
            return;
        }
        match self.workspace.own(&account, person) {
            Ok(()) => {
                let by = self.workspace.known_as(&account);
                self.workspace.access.note(azul_appkit::update::unix_now(), &by, person.unwrap_or_default(), azworkspace_core::access::audit::Act::BecameOwner, None, Vec::new(), None);
                out.push(Effect::Save);
            }
            Err(words) => self.notice = Some(words),
        }
    }

    /// The role of the actor in the workspace.
    pub(crate) fn actor_role(&self) -> Option<Role> {
        if self.team.file.is_some() && self.has_sign_in() {
            return self.team_me().filter(|_| !self.login.shown() || self.answers_for.is_some()).map(|(_, role)| role);
        }
        self.workspace.acting_role(&self.actor())
    }

    /// The actions on a group (`None`: the top level) the actor may do.
    pub(crate) fn allowed(&self, target: Option<&str>) -> Vec<GroupAction> {
        let actor = self.actor();
        let c = GroupCtx { actor: &actor, today: self.today(), limits: &self.limits };
        self.workspace.allowed_actions(&c, target)
    }
}

/// The name of a group in the words of the window ("everyone" has none of its own, and a group
/// may have no name at all: the registry keeps the name sealed and optional).
pub(crate) fn group_name(group: &Group) -> String {
    if group.kind == GroupKind::Everyone {
        t("azworkspace-groups-everyone-name")
    } else if group.name.trim().is_empty() {
        t("azworkspace-groups-unnamed")
    } else {
        group.name.clone()
    }
}

/// What the person `named`, by the id or a mail address, is called: the name, and what tells them from somebody of the same name. One without a name is
/// called by the address, one who left by the name they had.
pub(crate) fn person_name(ws: &Ws, named: &str) -> String {
    let Some(person) = ws.workspace.person(named) else {
        return ws.workspace.access.left_person(named).unwrap_or(named).to_string();
    };
    let name = person.name.trim();
    if name.is_empty() {
        return person.address().unwrap_or_else(|| person.id.clone());
    }
    let same: Vec<&Person> = ws.workspace.people.iter().filter(|other| other.name.trim().eq_ignore_ascii_case(name)).collect();
    if same.len() < 2 {
        return name.to_string();
    }
    let has_role_alone = same.iter().filter(|other| other.address().is_none() && other.role == person.role).count() == 1;
    let beside = match person.address() {
        Some(address) => address,
        None if has_role_alone => t(crate::ws_mail::role_words(person.role)),
        None => (same.iter().take_while(|other| other.id != person.id).count() + 1).to_string(),
    };
    format!("{name} ({beside})")
}

const MONTHS: [&str; 12] = [
    "azworkspace-month-1",
    "azworkspace-month-2",
    "azworkspace-month-3",
    "azworkspace-month-4",
    "azworkspace-month-5",
    "azworkspace-month-6",
    "azworkspace-month-7",
    "azworkspace-month-8",
    "azworkspace-month-9",
    "azworkspace-month-10",
    "azworkspace-month-11",
    "azworkspace-month-12",
];

/// The year, the month and the day of a day number (days since 1970-01-01, the civil calendar).
fn civil(day: u32) -> (i64, usize, u64) {
    let z = i64::from(day) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(m <= 2);
    (year, usize::try_from(m - 1).unwrap_or(0).min(11), u64::try_from(d).unwrap_or(1))
}

/// A day number as "10 Mar" in the language of the window.
pub(crate) fn date_words(day: u32) -> String {
    let (_, month, d) = civil(day);
    t_args("azworkspace-date", &[("day", Arg::from(d)), ("month", Arg::from(t(MONTHS[month])))])
}

/// The same with its year: "10 Mar 2027".
pub(crate) fn date_year_words(day: u32) -> String {
    format!("{} {}", date_words(day), civil(day).0)
}

/// The rules of a group (all eight at the values of a new workspace) with one field at `value`.
fn policy_with(field: PolicyField, value: RuleValue) -> Policy {
    let mut policy = Policy::default();
    match (field, value) {
        (PolicyField::MaxDevices, RuleValue::Devices(n)) => policy.max_devices = n,
        (PolicyField::CredentialHours, RuleValue::Hours(h)) => policy.credential_hours = h,
        (PolicyField::DeviceApproval, RuleValue::Approval(a)) => policy.device_approval = a,
        (PolicyField::SsoRequired, RuleValue::Flag(on)) => policy.sso_required = on,
        (PolicyField::PasskeyRecovery, RuleValue::Flag(on)) => policy.passkey_recovery = on,
        (PolicyField::Audit, RuleValue::Audit(a)) => policy.audit = a,
        (PolicyField::BrowserDevices, RuleValue::Flag(on)) => policy.browser_devices = on,
        (PolicyField::ExternalSharing, RuleValue::Sharing(s)) => policy.external_sharing = s,
        _ => {}
    }
    policy
}

/// The words of one value of one rule.
pub(crate) fn value_words(field: PolicyField, value: RuleValue) -> String {
    crate::ws_look::say(&field.value_words(&policy_with(field, value)))
}

/// The values a rule offers in the sheet.
pub(crate) fn options(field: PolicyField) -> Vec<RuleValue> {
    match field {
        PolicyField::MaxDevices => [1, 3, 5, 8, 10].into_iter().map(RuleValue::Devices).collect(),
        PolicyField::CredentialHours => [1, 4, 12, 24, 72].into_iter().map(RuleValue::Hours).collect(),
        PolicyField::DeviceApproval => vec![RuleValue::Approval(Approval::SelfOrQuorum), RuleValue::Approval(Approval::SelfOnly)],
        PolicyField::SsoRequired | PolicyField::PasskeyRecovery | PolicyField::BrowserDevices => vec![RuleValue::Flag(true), RuleValue::Flag(false)],
        PolicyField::Audit => vec![RuleValue::Audit(Audit::None), RuleValue::Audit(Audit::Admin), RuleValue::Audit(Audit::AccessSummary), RuleValue::Audit(Audit::AccessFull)],
        PolicyField::ExternalSharing => vec![RuleValue::Sharing(Sharing::Allowed), RuleValue::Sharing(Sharing::SameWorkspaceOnly)],
    }
}

/// The value a patch sets for a field.
pub(crate) fn set_value(patch: &PolicyPatch, field: PolicyField) -> Option<RuleValue> {
    match field {
        PolicyField::MaxDevices => patch.max_devices.map(RuleValue::Devices),
        PolicyField::CredentialHours => patch.credential_hours.map(RuleValue::Hours),
        PolicyField::DeviceApproval => patch.device_approval.map(RuleValue::Approval),
        PolicyField::SsoRequired => patch.sso_required.map(RuleValue::Flag),
        PolicyField::PasskeyRecovery => patch.passkey_recovery.map(RuleValue::Flag),
        PolicyField::Audit => patch.audit.map(RuleValue::Audit),
        PolicyField::BrowserDevices => patch.browser_devices.map(RuleValue::Flag),
        PolicyField::ExternalSharing => patch.external_sharing.map(RuleValue::Sharing),
    }
}

/// Sets (or, with `None`, takes away) one field of a patch.
fn put_value(patch: &mut PolicyPatch, field: PolicyField, value: Option<RuleValue>) {
    match (field, value) {
        (PolicyField::MaxDevices, Some(RuleValue::Devices(n))) => patch.max_devices = Some(n),
        (PolicyField::MaxDevices, _) => patch.max_devices = None,
        (PolicyField::CredentialHours, Some(RuleValue::Hours(h))) => patch.credential_hours = Some(h),
        (PolicyField::CredentialHours, _) => patch.credential_hours = None,
        (PolicyField::DeviceApproval, Some(RuleValue::Approval(a))) => patch.device_approval = Some(a),
        (PolicyField::DeviceApproval, _) => patch.device_approval = None,
        (PolicyField::SsoRequired, Some(RuleValue::Flag(on))) => patch.sso_required = Some(on),
        (PolicyField::SsoRequired, _) => patch.sso_required = None,
        (PolicyField::PasskeyRecovery, Some(RuleValue::Flag(on))) => patch.passkey_recovery = Some(on),
        (PolicyField::PasskeyRecovery, _) => patch.passkey_recovery = None,
        (PolicyField::Audit, Some(RuleValue::Audit(a))) => patch.audit = Some(a),
        (PolicyField::Audit, _) => patch.audit = None,
        (PolicyField::BrowserDevices, Some(RuleValue::Flag(on))) => patch.browser_devices = Some(on),
        (PolicyField::BrowserDevices, _) => patch.browser_devices = None,
        (PolicyField::ExternalSharing, Some(RuleValue::Sharing(s))) => patch.external_sharing = Some(s),
        (PolicyField::ExternalSharing, _) => patch.external_sharing = None,
    }
}

/// The first kind a group may have inside `parent` (`None`: on the top level): a team when it fits.
pub(crate) fn first_kind_in(ws: &Ws, parent: Option<&str>) -> GroupKind {
    let above = parent.and_then(|p| ws.workspace.groups.get(p)).map(|g| g.kind);
    kinds_in(above).first().copied().unwrap_or(GroupKind::Team)
}

/// The kinds a group may have inside a group of kind `above` (`None`: on the top level), in the
/// order the sheet offers them.
pub(crate) fn kinds_in(above: Option<GroupKind>) -> Vec<GroupKind> {
    [GroupKind::Team, GroupKind::Department, GroupKind::Project].into_iter().filter(|kind| above.is_none_or(|parent| kind.fits_in(parent))).collect()
}

/// Somebody took the person out while a question about them was open.
fn gone() -> Words {
    Words::new("azworkspace-people-gone")
}

/// Whether a model command worked; its notes go to the notice, its refusal too.
fn worked(ws: &mut Ws, result: Outcome<Vec<Words>>, out: &mut Vec<Effect>) -> bool {
    match result {
        Ok(notes) => {
            ws.notice = notes.into_iter().next();
            out.push(Effect::Save);
            true
        }
        Err(words) => {
            ws.notice = Some(words);
            false
        }
    }
}

/// Where the window goes after a sheet of a group is done: a phone back to the group, a desktop
/// to the page.
fn back_to(ws: &mut Ws, group: Option<&str>) {
    ws.sheet = match (ws.phone, group) {
        (true, Some(group)) => Sheet::Groups(GroupSheet::Detail { group: group.to_string() }),
        _ => Sheet::None,
    };
}

fn open_group(ws: &mut Ws, id: &str) {
    ws.groups_ui.group = Some(id.to_string());
    if ws.phone {
        ws.sheet = Sheet::Groups(GroupSheet::Detail { group: id.to_string() });
    }
}

/// Goes to the page of the groups, with this one open.
pub(crate) fn show(ws: &mut Ws, id: &str) {
    ws.open_view(crate::ws_nav::Section::People, crate::ws_nav::View::Groups);
    open_group(ws, id);
}

/// Opens a sheet with its form empty (or with what the sheet is about).
fn open_sheet(ws: &mut Ws, sheet: GroupSheet) {
    ws.drafts.group_query.clear();
    ws.drafts.group_name.clear();
    ws.groups_ui.pick = None;
    ws.groups_ui.role = None;
    ws.groups_ui.until = None;
    ws.groups_ui.kind = None;
    ws.groups_ui.target = None;
    ws.groups_ui.rules = PolicyPatch::default();
    ws.access_ui.successor = None;
    ws.access_ui.choice = azworkspace_core::access::plan::Choice::default();
    ws.access_ui.decided.clear();
    ws.access_ui.release = None;
    ws.field = Field::None;
    match &sheet {
        GroupSheet::New { rename: Some(id), .. } => {
            ws.drafts.group_name = ws.workspace.groups.get(id).map(|g| g.name.clone()).unwrap_or_default();
        }
        GroupSheet::Rules { group, edit: true } => {
            ws.groups_ui.rules = ws.workspace.groups.get(group).map(|g| g.policy.clone()).unwrap_or_default();
        }
        _ => {}
    }
    ws.notice = None;
    ws.sheet = Sheet::Groups(sheet);
}

/// The roles that may be pressed: the ones the actor may name.
fn may_name(ws: &Ws, from: Role, to: Role) -> bool {
    let Some(me) = ws.actor_role() else { return false };
    me.allows(Action::ManagePeople) && (me.allows(Action::ManageOwners) || (from != Role::Owner && to != Role::Owner))
}

/// Why the actor may not give `person` the role `to`: the button is off and says it. `None` when they may, and for the role that the person has.
pub(crate) fn role_refused(ws: &Ws, person: &Person, to: Role) -> Option<Words> {
    let not_allowed = || Some(Words::new("azworkspace-groups-not-allowed"));
    if !ws.actor_role().is_some_and(|me| me.allows(Action::ManagePeople)) {
        return not_allowed();
    }
    if person.role == to {
        return None;
    }
    if !may_name(ws, person.role, to) {
        return not_allowed();
    }
    let waits = || if person.role == Role::Owner { owner_waits(ws, &person.id) } else { None };
    ws.workspace.check_role(&person.id, to).err().or_else(waits)
}

/// Why another owner of the shared workspace cannot be taken out now, or get a lower role: somebody asks first, and it takes two days. `None`: nothing
/// has to be waited for.
pub(crate) fn owner_waits(ws: &Ws, person: &str) -> Option<Words> {
    let now = ws.clock();
    match ws.workspace.leaving(person, &ws.actor(), now) {
        Leaving::AtOnce => None,
        Leaving::NotAsked => Some(Words::new("azworkspace-owner-waits")),
        Leaving::From(at) => Some(Words::new("azworkspace-owner-goes-in").arg("name", person_name(ws, person)).arg("hours", hours_until(at, now))),
    }
}

/// The hours from `now` to `at`, an hour that has begun as a whole one.
pub(crate) fn hours_until(at: u64, now: u64) -> u64 {
    at.saturating_sub(now).div_ceil(3600)
}

/// Why the actor may not remove the person: the button is off and says it.
pub(crate) fn removal_refused(ws: &Ws, person: &str) -> Option<Words> {
    if !ws.allowed(None).contains(&GroupAction::SetMemberRole) {
        return Some(Words::new("azworkspace-groups-not-allowed"));
    }
    let actor = ws.actor();
    let c = GroupCtx { actor: &actor, today: ws.today(), limits: &ws.limits };
    ws.workspace.check_removal(&c, person).err().or_else(|| owner_waits(ws, person))
}

/// Whether the person here is an owner: who asks another one to go, and who says that one stays.
fn is_owner(ws: &Ws) -> bool {
    ws.actor_role().is_some_and(|role| role.allows(Action::ManageOwners))
}

/// The workspace was shared under the wrong name, and the person who was picked is the right owner. They get their invitation next, when they are not in.
fn hand_over(ws: &mut Ws, actor: &str, out: &mut Vec<Effect>) {
    use azworkspace_core::access::audit::Act as LogAct;
    let Some(right) = ws.groups_ui.pick.clone() else {
        ws.notice = Some(Words::new("azworkspace-groups-pick-person"));
        return;
    };
    let now = ws.clock();
    let result = if is_owner(ws) && ws.team.file.is_some() { ws.workspace.hand_over(actor, &right, now) } else { Err(Words::new("azworkspace-groups-not-allowed")) };
    if !worked(ws, result.map(|()| Vec::new()), out) {
        return;
    }
    for (person, act) in [(right.as_str(), LogAct::MadeOwner), (actor, LogAct::AskedToGo)] {
        ws.workspace.access.note(now, actor, person, act, None, Vec::new(), None);
    }
    ws.sheet = Sheet::None;
    if ws.workspace.person(&right).is_some_and(|person| person.member.is_none()) {
        crate::ws_invite::open(ws, Some(right), out);
    }
}

/// An owner shall go, or stays after all.
fn change_leaving(ws: &mut Ws, actor: &str, person: &str, act: azworkspace_core::access::audit::Act, result: Outcome<()>, out: &mut Vec<Effect>) {
    let now = ws.clock();
    if worked(ws, result.map(|()| Vec::new()), out) {
        ws.workspace.access.note(now, actor, person, act, None, Vec::new(), None);
    }
}

/// What the buttons of the people sections do. A change that takes access away is asked about first.
pub(crate) fn reduce(ws: &mut Ws, act: PeopleAct, out: &mut Vec<Effect>) {
    if may_take_away(&act) {
        crate::ws_access::guarded(ws, crate::ws_actions::Act::People(act.clone()), |ws, out| change(ws, act, out), out);
    } else {
        change(ws, act, out);
    }
}

fn change(ws: &mut Ws, act: PeopleAct, out: &mut Vec<Effect>) {
    let actor = ws.actor();
    let today = ws.today();
    match act {
        PeopleAct::Refresh => {}
        PeopleAct::OpenPerson(person) => {
            ws.groups_ui.person = Some(person.clone());
            ws.groups_ui.role_ask = None;
            if ws.phone {
                ws.sheet = Sheet::Groups(GroupSheet::Person { person });
            }
        }
        PeopleAct::AskRole { person, role } => {
            ws.groups_ui.role_ask = None;
            match ws.workspace.person(&person).map(|p| (p.role, role_refused(ws, p, role))) {
                Some((_, Some(why))) => ws.notice = Some(why),
                Some((current, None)) if current != role => ws.groups_ui.role_ask = Some((person, role)),
                // the role is the one they have
                Some((_, None)) => {}
                None => ws.notice = Some(gone()),
            }
        }
        PeopleAct::CancelRole => ws.groups_ui.role_ask = None,
        PeopleAct::ConfirmRole => {
            if let Some((person, role)) = ws.groups_ui.role_ask.take() {
                if let Some(why) = ws.workspace.person(&person).filter(|p| p.role == Role::Owner && role != Role::Owner).and_then(|p| owner_waits(ws, &p.id)) {
                    ws.notice = Some(why);
                    return;
                }
                match ws.workspace.person(&person).map(|p| may_name(ws, p.role, role)) {
                    Some(true) => {
                        let result = ws.workspace.set_role(&person, role).map(|()| Vec::new());
                        worked(ws, result, out);
                    }
                    Some(false) => ws.notice = Some(Words::new("azworkspace-groups-not-allowed")),
                    None => ws.notice = Some(gone()),
                }
            }
        }
        PeopleAct::IsMe(person) => {
            let may = ws.workspace.person(&person).is_some_and(|entry| crate::ws_people::may_be_me(ws, entry));
            let result = if may { ws.workspace.maker_is(&person) } else { Err(Words::new("azworkspace-groups-not-allowed")) };
            if worked(ws, result.map(|()| Vec::new()), out) {
                ws.workspace.access.note(azul_appkit::update::unix_now(), &actor, &person, azworkspace_core::access::audit::Act::BecameOwner, None, Vec::new(), None);
                ws.groups_ui.person = Some(person);
            }
        }
        PeopleAct::NotMe => {
            let account = ws.login.signed_in_id().unwrap_or_default().to_string();
            let result = if ws.team.file.is_some() {
                Err(Words::new("azworkspace-people-not-me-shared"))
            } else if ws.team.busy {
                Err(Words::new("azworkspace-busy-team"))
            } else {
                ws.workspace.not_me(&account)
            };
            let entry = result.as_ref().ok().cloned();
            if worked(ws, result.map(|_person| Vec::new()), out) {
                let person = entry.as_deref().unwrap_or_default();
                ws.workspace.access.note(azul_appkit::update::unix_now(), &actor, person, azworkspace_core::access::audit::Act::LostAccount, None, Vec::new(), None);
                // the page shows the entry: its role, its groups and what it still holds
                ws.groups_ui.person = entry;
            }
        }
        PeopleAct::HandOver => hand_over(ws, &actor, out),
        PeopleAct::AskToLeave(person) => {
            let now = ws.clock();
            let result = if is_owner(ws) { ws.workspace.ask_to_leave(&person, now) } else { Err(Words::new("azworkspace-groups-not-allowed")) };
            change_leaving(ws, &actor, &person, azworkspace_core::access::audit::Act::AskedToGo, result, out);
        }
        PeopleAct::LetStay(person) => {
            let result = if is_owner(ws) { ws.workspace.let_stay(&person) } else { Err(Words::new("azworkspace-groups-not-allowed")) };
            change_leaving(ws, &actor, &person, azworkspace_core::access::audit::Act::Stays, result, out);
        }
        PeopleAct::OpenGroup(id) => open_group(ws, &id),
        PeopleAct::Fold(id) => {
            if let Some(at) = ws.groups_ui.folded.iter().position(|f| *f == id) {
                ws.groups_ui.folded.remove(at);
            } else {
                ws.groups_ui.folded.push(id);
            }
        }
        PeopleAct::ToggleInside => ws.groups_ui.direct_only = !ws.groups_ui.direct_only,
        PeopleAct::Sheet(sheet) => {
            let looks = matches!(sheet, GroupSheet::Offboard { .. } | GroupSheet::Places { .. } | GroupSheet::Lost { .. });
            open_sheet(ws, sheet);
            if looks {
                crate::ws_access::look(ws, false, out);
            }
        }
        PeopleAct::PlaceOfGroup { place, group, on } => {
            if !ws.allowed(None).contains(&GroupAction::SetMemberRole) {
                ws.notice = Some(Words::new("azworkspace-groups-not-allowed"));
                return;
            }
            let bindings = &mut ws.workspace.access.bindings;
            bindings.retain(|b| b.place != place);
            if on {
                bindings.push(azworkspace_core::access::model::Binding { place, group });
            }
            out.push(Effect::Save);
        }
        PeopleAct::PickPerson(person) => pick_person(ws, &person, today),
        PeopleAct::ChangeMember { group, person } => {
            open_sheet(ws, GroupSheet::Add { group });
            pick_person(ws, &person, today);
        }
        PeopleAct::Back(group) => back_to(ws, group.as_deref()),
        PeopleAct::PickRole(role) => ws.groups_ui.role = Some(role),
        PeopleAct::PickUntil(days) => ws.groups_ui.until = days,
        PeopleAct::AddMember(group) => {
            let Some(person) = ws.groups_ui.pick.clone() else {
                ws.notice = Some(Words::new("azworkspace-groups-pick-person"));
                return;
            };
            let role = ws.groups_ui.role.unwrap_or(GroupRole::Member);
            let end = ws.groups_ui.until.map(|days| today.saturating_add(days));
            let c = GroupCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.add_member(&c, &group, &person, role, end).map(|()| Vec::new());
            if worked(ws, result, out) {
                ws.groups_ui.pick = None;
                back_to(ws, Some(&group));
            }
        }
        PeopleAct::RemoveMember { group, person } => {
            let c = GroupCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.remove_member(&c, &group, &person).map(|()| Vec::new());
            worked(ws, result, out);
        }
        PeopleAct::PickKind(kind) => ws.groups_ui.kind = Some(kind),
        PeopleAct::SaveGroup => save_group(ws, &actor, today, out),
        PeopleAct::PickTarget(target) => ws.groups_ui.target = Some(target),
        PeopleAct::MoveGroup(id) => {
            let Some(target) = ws.groups_ui.target.clone() else {
                ws.notice = Some(Words::new("azworkspace-groups-pick-place"));
                return;
            };
            let c = GroupCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.move_group(&c, &id, target.as_deref());
            if worked(ws, result, out) {
                back_to(ws, Some(&id));
            }
        }
        PeopleAct::Archive { group, archive } => {
            let state = if archive { GroupState::Archived } else { GroupState::Active };
            let c = GroupCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_group_state(&c, &group, state).map(|()| Vec::new());
            worked(ws, result, out);
        }
        PeopleAct::GuestsUp(up) => {
            let c = GroupCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_guest_membership_goes_up(&c, up).map(|()| vec![Words::new(if up { "azworkspace-groups-guests-set-up" } else { "azworkspace-groups-guests-set-stay" })]);
            worked(ws, result, out);
        }
        PeopleAct::SetEnd { group, days } => {
            let c = GroupCtx { actor: &actor, today, limits: &ws.limits };
            let end = days.map(|days| today.saturating_add(days));
            let result = ws.workspace.set_project_end(&c, &group, end).map(|()| Vec::new());
            worked(ws, result, out);
        }
        PeopleAct::Rule(field, value) => put_value(&mut ws.groups_ui.rules, field, value),
        PeopleAct::ClearRules => ws.groups_ui.rules = PolicyPatch::default(),
        PeopleAct::SaveRules(group) => {
            let c = GroupCtx { actor: &actor, today, limits: &ws.limits };
            let patch = ws.groups_ui.rules.clone();
            let result = ws.workspace.set_group_policy(&c, &group, patch);
            if worked(ws, result, out) {
                back_to(ws, Some(&group));
            }
        }
        PeopleAct::DeleteGroup(id) => {
            let name = ws.workspace.groups.get(&id).map_or_else(|| id.clone(), group_name);
            let c = GroupCtx { actor: &actor, today, limits: &ws.limits };
            match ws.workspace.delete_group(&c, &id) {
                Ok(()) => {
                    ws.notice = Some(Words::new("azworkspace-groups-deleted").arg("name", name));
                    if ws.groups_ui.group.as_deref() == Some(id.as_str()) {
                        ws.groups_ui.group = None;
                    }
                    ws.groups_ui.folded.retain(|folded| *folded != id);
                    ws.sheet = Sheet::None;
                    out.push(Effect::Save);
                }
                Err(words) => ws.notice = Some(words),
            }
        }
        PeopleAct::Offboard(person) => crate::ws_access::reduce(ws, crate::ws_access::AccessAct::Remove(person), out),
    }
}

/// A person is picked in the add sheet. One who is in the group already shows their role and
/// end day, to be changed.
fn pick_person(ws: &mut Ws, person: &str, today: u32) {
    let group = match &ws.sheet {
        Sheet::Groups(GroupSheet::Add { group }) => Some(group.clone()),
        _ => None,
    };
    if let Some(m) = group.and_then(|g| ws.workspace.groups.membership(&g, person).cloned()) {
        ws.groups_ui.role = Some(m.role);
        ws.groups_ui.until = m.expires_on.map(|end| end.saturating_sub(today));
    }
    ws.groups_ui.pick = Some(person.to_string());
}

/// "Make the group" or "Rename" of the name sheet.
fn save_group(ws: &mut Ws, actor: &str, today: u32, out: &mut Vec<Effect>) {
    let Sheet::Groups(GroupSheet::New { parent, rename }) = ws.sheet.clone() else { return };
    let name = ws.drafts.group_name.clone();
    let c = GroupCtx { actor, today, limits: &ws.limits };
    if let Some(id) = rename {
        let result = ws.workspace.rename_group(&c, &id, &name);
        if worked(ws, result, out) {
            back_to(ws, Some(&id));
        }
        return;
    }
    let kind = ws.groups_ui.kind.unwrap_or_else(|| first_kind_in(ws, parent.as_deref()));
    let c = GroupCtx { actor, today, limits: &ws.limits };
    match ws.workspace.create_group(&c, &name, kind, parent.as_deref()) {
        Ok(added) => {
            ws.notice = added.notes.into_iter().next();
            if let Some(parent) = &parent {
                ws.groups_ui.folded.retain(|f| f != parent);
            }
            ws.groups_ui.group = Some(added.id.clone());
            out.push(Effect::Save);
            back_to(ws, Some(&added.id));
        }
        Err(words) => ws.notice = Some(words),
    }
}

#[cfg(test)]
#[path = "ws_groups_test.rs"]
mod ws_groups_test;

#[cfg(test)]
#[path = "ws_groups_delete_test.rs"]
mod ws_groups_delete_test;

#[cfg(test)]
#[path = "ws_groups_guests_test.rs"]
mod ws_groups_guests_test;
