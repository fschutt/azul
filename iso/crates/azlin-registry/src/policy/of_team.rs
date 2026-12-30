//! The rules of an account, as the team log has them, put into the columns of the registry.
//!
//! The rules count in the state of the log, and everybody can work that state out from the entries. The columns are a copy for the
//! orders that need one field and have no state at hand. Example: a refresh reads how long a credential lives.
//!
//! | the rule | where it goes |
//! |---|---|
//! | the fields that the registry reads itself | [`PolicyCore`], field by field |
//! | links, file requests, updates, padding | [`PolicyRest`], in the bytes that `azlin_teamlog::policy_patch_bytes` has for them |
//!
//! Every field of [`Policy`] is taken out by name here. So a new rule does not compile until somebody has said where it goes.

use azlin_policy::{
    LinkPolicy, LinkPolicyPatch, Policy, PolicyPatch, RequestPolicy, RequestPolicyPatch,
};
use azlin_regbase::AccountKind;
use azlin_teamlog::policy_patch_bytes;

use super::{AccountPolicy, AuditLevel, DeviceApproval, ExternalSharing, PolicyCore, PolicyRest};
use crate::account::PolicyDefaults;

/// The rules with which an account of a kind begins: the table of `libs/policy`.
///
/// Caller: the dispatcher of the node (`Checks::defaults`).
#[derive(Clone, Copy, Debug, Default)]
pub struct ByKind;

impl PolicyDefaults for ByKind {
    fn policy_for(&self, kind: AccountKind) -> AccountPolicy {
        AccountPolicy::from(&Policy::defaults(kind))
    }
}

impl From<&Policy> for AccountPolicy {
    fn from(policy: &Policy) -> AccountPolicy {
        let Policy {
            credential_ttl,
            device_approval,
            max_devices_per_member,
            managed_default,
            sso_required,
            sso_max_age,
            enroll_hold,
            passkey_recovery,
            escrow_open_wait,
            audit_level,
            admin_quorum,
            link_policy,
            request_policy,
            browser_devices,
            external_sharing,
            updates,
            padding,
        } = policy;
        AccountPolicy {
            core: PolicyCore {
                credential_ttl: *credential_ttl,
                device_approval: match device_approval {
                    azlin_policy::DeviceApproval::SelfOnly => DeviceApproval::SelfOnly,
                    azlin_policy::DeviceApproval::SelfOrQuorum => DeviceApproval::SelfOrQuorum,
                },
                max_devices_per_member: *max_devices_per_member,
                managed_default: managed_default.is_managed(),
                sso_required: *sso_required,
                sso_max_age: *sso_max_age,
                enroll_hold: *enroll_hold,
                passkey_recovery: *passkey_recovery,
                escrow_open_wait: *escrow_open_wait,
                audit_level: match audit_level {
                    azlin_policy::AuditLevel::None => AuditLevel::None,
                    azlin_policy::AuditLevel::Admin => AuditLevel::Admin,
                    azlin_policy::AuditLevel::AccessSummary => AuditLevel::AccessSummary,
                    azlin_policy::AuditLevel::AccessFull => AuditLevel::AccessFull,
                },
                admin_quorum: admin_quorum.get(),
                browser_devices: *browser_devices,
                external_sharing: match external_sharing {
                    azlin_policy::ExternalSharing::Allowed => ExternalSharing::Allowed,
                    azlin_policy::ExternalSharing::SameWorkspaceOnly => {
                        ExternalSharing::SameWorkspaceOnly
                    }
                },
            },
            rest: PolicyRest::from(&PolicyPatch {
                link_policy: every_link_rule(link_policy),
                request_policy: every_request_rule(request_policy),
                updates: Some(*updates),
                padding: Some(*padding),
                ..PolicyPatch::none()
            }),
        }
    }
}

impl From<&PolicyPatch> for PolicyRest {
    /// The rules that a patch sets. Example: the row of a group that forbids public links.
    fn from(patch: &PolicyPatch) -> PolicyRest {
        PolicyRest(policy_patch_bytes(patch))
    }
}

/// A patch that sets every rule for links.
fn every_link_rule(rules: &LinkPolicy) -> LinkPolicyPatch {
    let LinkPolicy {
        audiences,
        max_expiry,
        password_for_anyone,
        force_preview_only,
        force_watermark,
        force_app_only,
        uploads,
        edit,
        comments,
        open_logs,
        slugs,
    } = rules;
    LinkPolicyPatch {
        audiences: Some(*audiences),
        max_expiry: Some(*max_expiry),
        password_for_anyone: Some(*password_for_anyone),
        force_preview_only: Some(*force_preview_only),
        force_watermark: Some(*force_watermark),
        force_app_only: Some(*force_app_only),
        uploads: Some(*uploads),
        edit: Some(*edit),
        comments: Some(*comments),
        open_logs: Some(*open_logs),
        slugs: Some(*slugs),
    }
}

/// A patch that sets every rule for file requests.
fn every_request_rule(rules: &RequestPolicy) -> RequestPolicyPatch {
    let RequestPolicy {
        allowed,
        max_expiry,
        max_files,
        max_bytes,
    } = rules;
    RequestPolicyPatch {
        allowed: Some(*allowed),
        max_expiry: Some(*max_expiry),
        max_files: Some(*max_files),
        max_bytes: Some(*max_bytes),
    }
}

#[cfg(test)]
#[path = "of_team_test.rs"]
mod tests;
