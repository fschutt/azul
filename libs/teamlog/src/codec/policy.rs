//! The bytes of the changes of a policy in a `policy_set` entry (planning/architecture.md section 5.10). Every
//! field is there, and a field that the entry does not change is written as missing. So a new field of the
//! policy does not compile until it has its place here.

use std::collections::BTreeSet;

use azlin_cbor::Value;
use azlin_policy::{
    AudienceClass, AudienceSet, AuditLevel, DeviceApproval, ExternalSharing, LinkPolicyPatch,
    ManagedDefault, PaddingPolicy, PolicyPatch, RequestPolicyPatch, UpdatePolicy,
};
use azlin_regbase::written::{fields, group};
use azlin_regbase::NotRead;
use azlin_seams::Span;

use super::Part;

numbers! {
    Span, |span| span.as_secs(), |number| Some(Span::from_secs(number));
}

words! {
    AudienceClass {
        1 Anyone,
        2 SignedIn,
        3 Members,
        4 People,
        5 Approval,
    }
    AuditLevel {
        1 None,
        2 Admin,
        3 AccessSummary,
        4 AccessFull,
    }
    DeviceApproval {
        1 SelfOnly,
        2 SelfOrQuorum,
    }
    ExternalSharing {
        1 Allowed,
        2 SameWorkspaceOnly,
    }
    ManagedDefault {
        1 No,
        2 Yes,
    }
    PaddingPolicy {
        1 None,
        2 Buckets,
        3 Full,
    }
    UpdatePolicy {
        1 Auto,
        2 Notify,
        3 ManagedByMdm,
    }
}

impl Part for AudienceSet {
    fn put(&self) -> Value {
        self.classes()
            .into_iter()
            .collect::<BTreeSet<AudienceClass>>()
            .put()
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        let classes = BTreeSet::<AudienceClass>::take(value)?;
        Ok(classes
            .into_iter()
            .fold(AudienceSet::NONE, AudienceSet::with))
    }
}

structs! {
    PolicyPatch {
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
    }
    LinkPolicyPatch {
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
    }
    RequestPolicyPatch {
        allowed,
        max_expiry,
        max_files,
        max_bytes,
    }
}
