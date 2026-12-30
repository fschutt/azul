//! The rules a group can make stricter, and what holds for a group in the end.
//!
//! The workspace has rules (how many devices a person may have, how long a sign-in lasts, whether
//! a link may leave the company). A group may change a rule only to a stricter value. A subgroup
//! may be stricter again. Never looser.
//!
//! What a group sets is a [`PolicyPatch`]: the fields it sets, the rest left alone. What holds
//! for a group is read from the top down: the workspace's [`Policy`], then the patch of each group
//! on the way, each one held to the level above it. A patch that is looser than what it inherits
//! is refused when it is set. If a group above becomes stricter later, the looser patch below
//! stays as it was written and reads as held back: [`PolicyRow::held_back`].
//!
//! **There is one list of all rules, and this is not it.** The crate `azlin-policy` has every rule of an account, which value of it is the stricter
//! one, and where it ends. The team log and the servers go by the same list. This module names the seven of them that the window offers for a
//! group ([`PolicyField::rule`]) and how they are saved, and asks `azlin-policy` for the rest. *Example:* whether 5 devices are stricter than 10 is
//! decided there, and that a rule of 1 device does not exist too: with one device nobody could change to a new computer.

use azlin_policy::{apply, check_tightens, clamp, ends, AccountKind, Field};
pub use azlin_policy::{AuditLevel as Audit, DeviceApproval as Approval, ExternalSharing as Sharing};
use azlin_seams::Span;
use serde::{Deserialize, Serialize};

use crate::words::Words;

const HOUR: u64 = 3600;

/// A value of a rule that is saved as a word. The words are the ones that the files of the workspace always had.
trait Word: Copy + 'static {
    const ALL: &'static [Self];
    fn word(self) -> &'static str;
}

impl Word for Approval {
    const ALL: &'static [Approval] = Approval::ALL;

    fn word(self) -> &'static str {
        match self {
            Approval::SelfOrQuorum => "SelfOrQuorum",
            Approval::SelfOnly => "SelfOnly",
        }
    }
}

impl Word for Audit {
    const ALL: &'static [Audit] = Audit::ALL;

    fn word(self) -> &'static str {
        match self {
            Audit::None => "None",
            Audit::Admin => "Admin",
            Audit::AccessSummary => "AccessSummary",
            Audit::AccessFull => "AccessFull",
        }
    }
}

impl Word for Sharing {
    const ALL: &'static [Sharing] = Sharing::ALL;

    fn word(self) -> &'static str {
        match self {
            Sharing::Allowed => "Allowed",
            Sharing::SameWorkspaceOnly => "SameWorkspaceOnly",
        }
    }
}

/// How such a value is saved.
mod saved {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    use super::Word;

    pub(super) fn serialize<T: Word, S: Serializer>(value: &T, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(value.word())
    }

    pub(super) fn deserialize<'de, T: Word, D: Deserializer<'de>>(from: D) -> Result<T, D::Error> {
        of_word(&String::deserialize(from)?)
    }

    pub(super) fn of_word<T: Word, E: Error>(word: &str) -> Result<T, E> {
        T::ALL.iter().copied().find(|value| value.word() == word).ok_or_else(|| E::custom(format!("a rule has no value {word:?}")))
    }
}

/// The same of a value that a group sets or leaves alone.
mod saved_if_set {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::Word;

    pub(super) fn serialize<T: Word, S: Serializer>(value: &Option<T>, to: S) -> Result<S::Ok, S::Error> {
        value.map(T::word).serialize(to)
    }

    pub(super) fn deserialize<'de, T: Word, D: Deserializer<'de>>(from: D) -> Result<Option<T>, D::Error> {
        Option::<String>::deserialize(from)?.map(|word| super::saved::of_word(&word)).transpose()
    }
}

/// The values of the seven rules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    /// Devices one person may have.
    pub max_devices: u8,
    /// How long a sign-in lasts, in hours.
    pub credential_hours: u16,
    /// Who approves a new device.
    #[serde(with = "saved")]
    pub device_approval: Approval,
    /// Whether sign-in goes through the company's login.
    pub sso_required: bool,
    /// What the audit records.
    #[serde(with = "saved")]
    pub audit: Audit,
    /// Whether the browser may hold a device.
    pub browser_devices: bool,
    /// Sharing outside the workspace.
    #[serde(with = "saved")]
    pub external_sharing: Sharing,
}

impl Policy {
    /// The rules a new workspace starts with: those of a business. Only a sign-in lasts longer here, 12 hours, so that a group has room to make it
    /// shorter. The team log starts a business at one hour; when the workspace reads its rules from the log, they replace these.
    #[must_use]
    pub fn business() -> Policy {
        Policy { credential_hours: 12, ..Policy::of(&azlin_policy::Policy::defaults(AccountKind::Business)) }
    }

    /// The seven rules out of all rules of an account.
    fn of(all: &azlin_policy::Policy) -> Policy {
        Policy {
            max_devices: all.max_devices_per_member,
            credential_hours: u16::try_from(all.credential_ttl.as_secs() / HOUR).unwrap_or(u16::MAX),
            device_approval: all.device_approval,
            sso_required: all.sso_required,
            audit: all.audit_level,
            browser_devices: all.browser_devices,
            external_sharing: all.external_sharing,
        }
    }

    /// All rules of an account with these seven: the others as a new business has them.
    fn all(&self) -> azlin_policy::Policy {
        apply(&azlin_policy::Policy::defaults(AccountKind::Business), &PolicyPatch::of(self).as_signed())
    }

    /// The stricter of two policies, field by field. The rule for a person who is in several groups.
    #[must_use]
    pub fn stricter_of(&self, other: &Policy) -> Policy {
        Policy::of(&clamp(&self.all(), &other.all()))
    }
}

impl Default for Policy {
    fn default() -> Policy {
        Policy::business()
    }
}

/// One of the seven rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PolicyField {
    /// Devices per person.
    MaxDevices,
    /// How long a sign-in lasts.
    CredentialHours,
    /// Who approves a new device.
    DeviceApproval,
    /// Sign-in through the company's login.
    SsoRequired,
    /// What the audit records.
    Audit,
    /// Devices in the browser.
    BrowserDevices,
    /// Sharing outside the workspace.
    ExternalSharing,
}

/// The seven rules in the order the screens list them.
pub static POLICY_FIELDS: [PolicyField; 7] = [
    PolicyField::MaxDevices,
    PolicyField::CredentialHours,
    PolicyField::DeviceApproval,
    PolicyField::SsoRequired,
    PolicyField::Audit,
    PolicyField::BrowserDevices,
    PolicyField::ExternalSharing,
];

impl PolicyField {
    /// The rule in the one list of all rules.
    #[must_use]
    pub const fn rule(self) -> Field {
        match self {
            PolicyField::MaxDevices => Field::MaxDevicesPerMember,
            PolicyField::CredentialHours => Field::CredentialTtl,
            PolicyField::DeviceApproval => Field::DeviceApproval,
            PolicyField::SsoRequired => Field::SsoRequired,
            PolicyField::Audit => Field::AuditLevel,
            PolicyField::BrowserDevices => Field::BrowserDevices,
            PolicyField::ExternalSharing => Field::ExternalSharing,
        }
    }

    /// The label of the rule, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            PolicyField::MaxDevices => "azworkspace-groups-rule-devices",
            PolicyField::CredentialHours => "azworkspace-groups-rule-signin",
            PolicyField::DeviceApproval => "azworkspace-groups-rule-approval",
            PolicyField::SsoRequired => "azworkspace-groups-rule-sso",
            PolicyField::Audit => "azworkspace-groups-rule-audit",
            PolicyField::BrowserDevices => "azworkspace-groups-rule-browser",
            PolicyField::ExternalSharing => "azworkspace-groups-rule-sharing",
        })
    }

    /// The value of this rule in `policy`, as words to show.
    #[must_use]
    pub fn value_words(self, policy: &Policy) -> Words {
        let flag = |on: bool| Words::new(if on { "azworkspace-groups-value-on" } else { "azworkspace-groups-value-off" });
        match self {
            PolicyField::MaxDevices => Words::new("azworkspace-groups-value-devices").arg("count", policy.max_devices),
            PolicyField::CredentialHours => Words::new("azworkspace-groups-value-hours").arg("count", policy.credential_hours),
            PolicyField::DeviceApproval => Words::new(match policy.device_approval {
                Approval::SelfOrQuorum => "azworkspace-groups-value-approval-quorum",
                Approval::SelfOnly => "azworkspace-groups-value-approval-self",
            }),
            PolicyField::SsoRequired => flag(policy.sso_required),
            PolicyField::Audit => Words::new(match policy.audit {
                Audit::None => "azworkspace-groups-value-audit-none",
                Audit::Admin => "azworkspace-groups-value-audit-admin",
                Audit::AccessSummary => "azworkspace-groups-value-audit-summary",
                Audit::AccessFull => "azworkspace-groups-value-audit-full",
            }),
            PolicyField::BrowserDevices => flag(policy.browser_devices),
            PolicyField::ExternalSharing => Words::new(match policy.external_sharing {
                Sharing::Allowed => "azworkspace-groups-value-sharing-allowed",
                Sharing::SameWorkspaceOnly => "azworkspace-groups-value-sharing-inside",
            }),
        }
    }

    /// Whether `child` is at least as strict as `parent` in this rule.
    #[must_use]
    pub fn at_least_as_strict(self, parent: &Policy, child: &Policy) -> bool {
        check_tightens(&parent.all(), &child.all()).map_or_else(|looser| looser.iter().all(|one| one.field != self.rule()), |()| true)
    }

    /// The smallest and the largest number of a rule that is one. `None`: every value of it is allowed.
    fn from_to(self) -> Option<(u64, u64)> {
        match self {
            PolicyField::MaxDevices => Some((ends::MAX_DEVICES.smallest.into(), ends::MAX_DEVICES.largest.into())),
            PolicyField::CredentialHours => Some((ends::CREDENTIAL_TTL.smallest.as_secs().div_ceil(HOUR), ends::CREDENTIAL_TTL.largest.as_secs() / HOUR)),
            PolicyField::DeviceApproval | PolicyField::SsoRequired | PolicyField::Audit | PolicyField::BrowserDevices | PolicyField::ExternalSharing => None,
        }
    }
}

/// What a group sets: each field is `Some` when the group sets it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyPatch {
    /// Devices per person.
    #[serde(default)]
    pub max_devices: Option<u8>,
    /// Sign-in length in hours.
    #[serde(default)]
    pub credential_hours: Option<u16>,
    /// Who approves a device.
    #[serde(default, with = "saved_if_set")]
    pub device_approval: Option<Approval>,
    /// Sign-in through the company's login.
    #[serde(default)]
    pub sso_required: Option<bool>,
    /// The audit.
    #[serde(default, with = "saved_if_set")]
    pub audit: Option<Audit>,
    /// Devices in the browser.
    #[serde(default)]
    pub browser_devices: Option<bool>,
    /// Sharing outside.
    #[serde(default, with = "saved_if_set")]
    pub external_sharing: Option<Sharing>,
}

impl PolicyPatch {
    /// The patch that sets every rule to the value of `policy`.
    fn of(policy: &Policy) -> PolicyPatch {
        PolicyPatch {
            max_devices: Some(policy.max_devices),
            credential_hours: Some(policy.credential_hours),
            device_approval: Some(policy.device_approval),
            sso_required: Some(policy.sso_required),
            audit: Some(policy.audit),
            browser_devices: Some(policy.browser_devices),
            external_sharing: Some(policy.external_sharing),
        }
    }

    /// The same patch as the team log signs it.
    #[must_use]
    pub fn as_signed(&self) -> azlin_policy::PolicyPatch {
        azlin_policy::PolicyPatch {
            max_devices_per_member: self.max_devices,
            credential_ttl: self.credential_hours.map(|hours| Span::hours(hours.into())),
            device_approval: self.device_approval,
            sso_required: self.sso_required,
            audit_level: self.audit,
            browser_devices: self.browser_devices,
            external_sharing: self.external_sharing,
            ..azlin_policy::PolicyPatch::none()
        }
    }

    /// The fields this patch sets, in screen order.
    #[must_use]
    pub fn sets(&self) -> Vec<PolicyField> {
        let set = self.as_signed().sets();
        POLICY_FIELDS.iter().copied().filter(|field| set.contains(&field.rule())).collect()
    }

    /// Whether the patch sets this field.
    #[must_use]
    pub fn is_set(&self, field: PolicyField) -> bool {
        self.sets().contains(&field)
    }

    /// Whether the patch sets nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sets().is_empty()
    }

    /// The policy `base` would have with only this field of the patch applied.
    fn with_field(&self, field: PolicyField, base: &Policy) -> Policy {
        let all = Policy::of(&apply(&base.all(), &self.as_signed()));
        let mut out = base.clone();
        match field {
            PolicyField::MaxDevices => out.max_devices = all.max_devices,
            PolicyField::CredentialHours => out.credential_hours = all.credential_hours,
            PolicyField::DeviceApproval => out.device_approval = all.device_approval,
            PolicyField::SsoRequired => out.sso_required = all.sso_required,
            PolicyField::Audit => out.audit = all.audit,
            PolicyField::BrowserDevices => out.browser_devices = all.browser_devices,
            PolicyField::ExternalSharing => out.external_sharing = all.external_sharing,
        }
        out
    }

    /// The first field whose value is out of its range, with the range.
    ///
    /// # Errors
    ///
    /// `azworkspace-groups-policy-range` with the field, the lowest and the highest value.
    pub fn check_range(&self) -> Result<(), Words> {
        let outside = self.as_signed().outside();
        let Some(field) = POLICY_FIELDS.iter().copied().find(|field| outside.iter().any(|one| one.field == field.rule())) else {
            return Ok(());
        };
        let rule = if field == PolicyField::MaxDevices { "devices" } else { "signin" };
        let (min, max) = field.from_to().unwrap_or_default();
        Err(Words::new("azworkspace-groups-policy-range").arg("rule", rule).arg("min", min).arg("max", max))
    }

    /// The fields in which this patch is looser than `inherited`: the policy the group would get
    /// from above. Empty when the patch only makes things stricter.
    #[must_use]
    pub fn loosens(&self, inherited: &Policy) -> Vec<PolicyField> {
        self.sets()
            .into_iter()
            .filter(|f| !f.at_least_as_strict(inherited, &self.with_field(*f, inherited)))
            .collect()
    }
}

/// Where the value of a rule comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The workspace's own rule.
    Workspace,
    /// The group with this id set it.
    Group(String),
}

/// One line of "the rules that hold for this group".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyRow {
    /// The rule.
    pub field: PolicyField,
    /// The value that holds, as words.
    pub value: Words,
    /// Who set it.
    pub source: Source,
    /// This group has a value of its own for the rule.
    pub set_here: bool,
    /// This group's own value is looser than what it inherits, so the inherited one holds.
    pub held_back: bool,
}

/// What holds for a group: the policy and one row per rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectivePolicy {
    /// The values that hold.
    pub policy: Policy,
    /// One row per rule, in screen order.
    pub rows: Vec<PolicyRow>,
}

/// Reads the policy from the top down: `base`, then each `(group id, patch)` in order, each patch
/// held to what is above it. `last_id` is the id of the group the answer is for (the last of the
/// path): its rows say whether it sets a field itself.
#[must_use]
pub fn resolve(base: &Policy, path: &[(&str, &PolicyPatch)], last_id: &str) -> EffectivePolicy {
    let mut policy = base.clone();
    let mut sources: Vec<Source> = POLICY_FIELDS.iter().map(|_| Source::Workspace).collect();
    let mut held: Vec<bool> = POLICY_FIELDS.iter().map(|_| false).collect();
    let mut here: Vec<bool> = POLICY_FIELDS.iter().map(|_| false).collect();
    for (id, patch) in path {
        for (i, field) in POLICY_FIELDS.iter().enumerate() {
            if !patch.is_set(*field) {
                continue;
            }
            let candidate = patch.with_field(*field, &policy);
            let own = *id == last_id;
            if field.at_least_as_strict(&policy, &candidate) {
                policy = candidate;
                sources[i] = Source::Group((*id).to_string());
                if own {
                    held[i] = false;
                }
            } else if own {
                held[i] = true;
            }
            if own {
                here[i] = true;
            }
        }
    }
    let rows = POLICY_FIELDS
        .iter()
        .enumerate()
        .map(|(i, field)| PolicyRow {
            field: *field,
            value: field.value_words(&policy),
            source: sources[i].clone(),
            set_here: here[i],
            held_back: held[i],
        })
        .collect();
    EffectivePolicy { policy, rows }
}

#[cfg(test)]
#[path = "group_policy_test.rs"]
mod group_policy_test;
