//! The bytes of a policy (planning/architecture.md section 5.10): the whole one in the first entry of an account,
//! and the changes of a `policy_set` entry. Every field is there, and a field that a change leaves alone is
//! written as missing. So a new field of the policy does not compile until it has its place here.
//!
//! Each rule has ends, and a value outside of them is not read ([`NotRead::OverLimit`]). Example: "a credential
//! lives for one second" would count at once, and nobody could sign in and take it back.

use std::collections::BTreeSet;

use azlin_cbor::Value;
use azlin_policy::{
    AudienceClass, AudienceSet, AuditLevel, DeviceApproval, ExternalSharing, LinkMakers,
    LinkPolicy, LinkPolicyPatch, ManagedDefault, PaddingPolicy, Policy, PolicyPatch, RequestPolicy,
    RequestPolicyPatch, UpdatePolicy,
};
use azlin_regbase::written::{fields, group};
use azlin_regbase::{ClientVersion, NotRead};
use azlin_seams::Span;

use super::Part;

numbers! {
    Span, |span| span.as_secs(), |number| Some(Span::secs(number));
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
    LinkMakers {
        1 Readers,
        2 Editors,
        3 Managers,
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
        let classes: BTreeSet<AudienceClass> = self.classes().into_iter().collect();
        Part::put(&classes)
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        let classes = <BTreeSet<AudienceClass> as Part>::take(value)?;
        Ok(classes
            .into_iter()
            .fold(AudienceSet::NONE, AudienceSet::with))
    }
}

/// The three numbers of a version, as azlin/1 writes one: `[0, 9, 2]`.
impl Part for ClientVersion {
    fn put(&self) -> Value {
        let parts = [self.major(), self.minor(), self.patch()];
        Value::Array(parts.map(|part| Value::Uint(u64::from(part))).to_vec())
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        let Some([major, minor, patch]) = value.as_array() else {
            return Err(NotRead::OtherKind);
        };
        let part = |value: &Value| {
            let number = value.as_uint().ok_or(NotRead::OtherKind)?;
            u16::try_from(number).map_err(|_| NotRead::OverLimit)
        };
        Ok(ClientVersion::new(part(major)?, part(minor)?, part(patch)?))
    }
}

/// A policy, or the changes of one: the fields in the order of their numbers, and no value outside of the ends
/// of its rule.
macro_rules! policies {
    ($($name:ident { $($field:ident,)+ })+) => {
        $(impl Part for $name {
            fn put(&self) -> Value {
                let $name { $($field,)+ } = self;
                group([$($field.put(),)+])
            }

            fn take(value: &Value) -> Result<Self, NotRead> {
                let [$($field,)+] = fields(value)?;
                let read = $name { $($field: Part::take($field)?,)+ };
                if read.outside().is_empty() {
                    Ok(read)
                } else {
                    Err(NotRead::OverLimit)
                }
            }
        })+
    };
}

policies! {
    Policy {
        credential_ttl,
        device_approval,
        max_devices_per_member,
        managed_default,
        sso_required,
        sso_max_age,
        escrow_open_wait,
        audit_level,
        admin_quorum,
        link_policy,
        request_policy,
        browser_devices,
        external_sharing,
        updates,
        padding,
        min_client,
    }
    PolicyPatch {
        credential_ttl,
        device_approval,
        max_devices_per_member,
        managed_default,
        sso_required,
        sso_max_age,
        escrow_open_wait,
        audit_level,
        admin_quorum,
        link_policy,
        request_policy,
        browser_devices,
        external_sharing,
        updates,
        padding,
        min_client,
    }
}

structs! {
    LinkPolicy {
        makers,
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
    RequestPolicy {
        allowed,
        max_expiry,
        max_files,
        max_bytes,
    }
    LinkPolicyPatch {
        makers,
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
