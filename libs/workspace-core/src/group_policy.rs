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
//! The eight fields are the ones a person can understand and an admin may want per group. Each
//! follows the same direction as the team log's policy: a smaller number of devices, a shorter
//! sign-in, a stricter approval, sign-in by the company, no recovery by passkey, a wider audit, no
//! browser devices and no sharing outside are the stricter values.

use serde::{Deserialize, Serialize};

use crate::words::Words;

/// Who approves a new device of a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Approval {
    /// The person's own device, or two admins.
    SelfOrQuorum,
    /// Only the person's own device. Stricter.
    SelfOnly,
}

/// What the audit records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Audit {
    /// Nothing beyond the signed log of admin changes.
    None,
    /// Admin actions.
    Admin,
    /// A summary of accesses.
    AccessSummary,
    /// Every access.
    AccessFull,
}

/// Whether files may be shared with people outside the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Sharing {
    /// Allowed.
    Allowed,
    /// Only inside the workspace. Stricter.
    SameWorkspaceOnly,
}

/// The values of the eight rules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    /// Devices one person may have: 1 to [`MAX_DEVICES`].
    pub max_devices: u8,
    /// How long a sign-in lasts, in hours: 1 to [`MAX_CREDENTIAL_HOURS`].
    pub credential_hours: u16,
    /// Who approves a new device.
    pub device_approval: Approval,
    /// Whether sign-in goes through the company's login.
    pub sso_required: bool,
    /// Whether a passkey may recover a person's keys.
    pub passkey_recovery: bool,
    /// What the audit records.
    pub audit: Audit,
    /// Whether the browser may hold a device.
    pub browser_devices: bool,
    /// Sharing outside the workspace.
    pub external_sharing: Sharing,
}

/// The most devices a rule may allow one person.
pub const MAX_DEVICES: u8 = 64;
/// The longest sign-in a rule may allow, in hours (30 days).
pub const MAX_CREDENTIAL_HOURS: u16 = 720;

impl Policy {
    /// The rules a new workspace starts with. A sign-in lasts 12 hours, as for a personal account,
    /// so that a group has room to make it shorter. The log starts a business account at one
    /// hour; when the workspace reads its rules from the log, they replace these.
    #[must_use]
    pub fn business() -> Policy {
        Policy {
            max_devices: 10,
            credential_hours: 12,
            device_approval: Approval::SelfOrQuorum,
            sso_required: false,
            passkey_recovery: false,
            audit: Audit::AccessSummary,
            browser_devices: true,
            external_sharing: Sharing::SameWorkspaceOnly,
        }
    }

    /// The stricter of two policies, field by field. The rule for a person who is in several groups.
    #[must_use]
    pub fn stricter_of(&self, other: &Policy) -> Policy {
        Policy {
            max_devices: self.max_devices.min(other.max_devices),
            credential_hours: self.credential_hours.min(other.credential_hours),
            device_approval: self.device_approval.max(other.device_approval),
            sso_required: self.sso_required || other.sso_required,
            passkey_recovery: self.passkey_recovery && other.passkey_recovery,
            audit: self.audit.max(other.audit),
            browser_devices: self.browser_devices && other.browser_devices,
            external_sharing: self.external_sharing.max(other.external_sharing),
        }
    }
}

impl Default for Policy {
    fn default() -> Policy {
        Policy::business()
    }
}

/// One of the eight rules.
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
    /// Recovery by passkey.
    PasskeyRecovery,
    /// What the audit records.
    Audit,
    /// Devices in the browser.
    BrowserDevices,
    /// Sharing outside the workspace.
    ExternalSharing,
}

/// The eight rules in the order the screens list them.
pub static POLICY_FIELDS: [PolicyField; 8] = [
    PolicyField::MaxDevices,
    PolicyField::CredentialHours,
    PolicyField::DeviceApproval,
    PolicyField::SsoRequired,
    PolicyField::PasskeyRecovery,
    PolicyField::Audit,
    PolicyField::BrowserDevices,
    PolicyField::ExternalSharing,
];

impl PolicyField {
    /// The label of the rule, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            PolicyField::MaxDevices => "azworkspace-groups-rule-devices",
            PolicyField::CredentialHours => "azworkspace-groups-rule-signin",
            PolicyField::DeviceApproval => "azworkspace-groups-rule-approval",
            PolicyField::SsoRequired => "azworkspace-groups-rule-sso",
            PolicyField::PasskeyRecovery => "azworkspace-groups-rule-passkey",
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
            PolicyField::PasskeyRecovery => flag(policy.passkey_recovery),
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
        match self {
            PolicyField::MaxDevices => child.max_devices <= parent.max_devices,
            PolicyField::CredentialHours => child.credential_hours <= parent.credential_hours,
            PolicyField::DeviceApproval => child.device_approval >= parent.device_approval,
            PolicyField::SsoRequired => child.sso_required >= parent.sso_required,
            PolicyField::PasskeyRecovery => child.passkey_recovery <= parent.passkey_recovery,
            PolicyField::Audit => child.audit >= parent.audit,
            PolicyField::BrowserDevices => child.browser_devices <= parent.browser_devices,
            PolicyField::ExternalSharing => child.external_sharing >= parent.external_sharing,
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
    #[serde(default)]
    pub device_approval: Option<Approval>,
    /// Sign-in through the company's login.
    #[serde(default)]
    pub sso_required: Option<bool>,
    /// Recovery by passkey.
    #[serde(default)]
    pub passkey_recovery: Option<bool>,
    /// The audit.
    #[serde(default)]
    pub audit: Option<Audit>,
    /// Devices in the browser.
    #[serde(default)]
    pub browser_devices: Option<bool>,
    /// Sharing outside.
    #[serde(default)]
    pub external_sharing: Option<Sharing>,
}

impl PolicyPatch {
    /// The fields this patch sets, in screen order.
    #[must_use]
    pub fn sets(&self) -> Vec<PolicyField> {
        POLICY_FIELDS.iter().copied().filter(|f| self.is_set(*f)).collect()
    }

    /// Whether the patch sets this field.
    #[must_use]
    pub fn is_set(&self, field: PolicyField) -> bool {
        match field {
            PolicyField::MaxDevices => self.max_devices.is_some(),
            PolicyField::CredentialHours => self.credential_hours.is_some(),
            PolicyField::DeviceApproval => self.device_approval.is_some(),
            PolicyField::SsoRequired => self.sso_required.is_some(),
            PolicyField::PasskeyRecovery => self.passkey_recovery.is_some(),
            PolicyField::Audit => self.audit.is_some(),
            PolicyField::BrowserDevices => self.browser_devices.is_some(),
            PolicyField::ExternalSharing => self.external_sharing.is_some(),
        }
    }

    /// Whether the patch sets nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sets().is_empty()
    }

    /// `base` with the value of `field` taken from this patch, when the patch sets it.
    fn put(&self, field: PolicyField, base: &mut Policy) {
        match field {
            PolicyField::MaxDevices => base.max_devices = self.max_devices.unwrap_or(base.max_devices),
            PolicyField::CredentialHours => base.credential_hours = self.credential_hours.unwrap_or(base.credential_hours),
            PolicyField::DeviceApproval => base.device_approval = self.device_approval.unwrap_or(base.device_approval),
            PolicyField::SsoRequired => base.sso_required = self.sso_required.unwrap_or(base.sso_required),
            PolicyField::PasskeyRecovery => base.passkey_recovery = self.passkey_recovery.unwrap_or(base.passkey_recovery),
            PolicyField::Audit => base.audit = self.audit.unwrap_or(base.audit),
            PolicyField::BrowserDevices => base.browser_devices = self.browser_devices.unwrap_or(base.browser_devices),
            PolicyField::ExternalSharing => base.external_sharing = self.external_sharing.unwrap_or(base.external_sharing),
        }
    }

    /// The policy `base` would have with only this field of the patch applied.
    fn with_field(&self, field: PolicyField, base: &Policy) -> Policy {
        let mut out = base.clone();
        self.put(field, &mut out);
        out
    }

    /// The first field whose value is out of its range, with the range.
    ///
    /// # Errors
    ///
    /// `azworkspace-groups-policy-range` with the field, the lowest and the highest value.
    pub fn check_range(&self) -> Result<(), Words> {
        if let Some(n) = self.max_devices {
            if n == 0 || n > MAX_DEVICES {
                return Err(Words::new("azworkspace-groups-policy-range").arg("rule", "devices").arg("min", 1).arg("max", MAX_DEVICES));
            }
        }
        if let Some(h) = self.credential_hours {
            if h == 0 || h > MAX_CREDENTIAL_HOURS {
                return Err(Words::new("azworkspace-groups-policy-range").arg("rule", "signin").arg("min", 1).arg("max", MAX_CREDENTIAL_HOURS));
            }
        }
        Ok(())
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
