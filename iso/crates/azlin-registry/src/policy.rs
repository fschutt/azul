//! The account policy as the registry stores and reads it (planning/architecture.md section 5.10
//! "The account policy (set by `policy_set`; groups inherit and may only tighten)"; COMMON-W1R R11;
//! build unit S9, lane W1-S9a).
//!
//! `azlin-policy` (S17b) owns the 5.10 TABLE: its types, its defaults per kind, tightening and its
//! doc-table test. This module holds only the plain fields the registry's units read, as data, with
//! NO defaults table and no `default_for` (R11): the defaults reach the registry through a glue
//! `From<&azlin_policy::Policy> for PolicyCore` written in the integration unit S9-int, with one
//! test per kind that compares both.
//!
//! - [`PolicyCore`]: the thirteen fields of section 5.10 that the registry units read or the
//!   members' flows depend on (`credential_ttl` S9b, `sso_required` and `sso_max_age` S9b,
//!   `enroll_hold`, `max_devices_per_member` and `device_approval` S9c, the rest by the glue and
//!   the policy-changed event). A field is added only with its reader: `PolicyCore::FIELDS` is
//!   pinned by a test.
//! - [`PolicyRest`]: the canonical bytes of the fields other units own (`link_policy`,
//!   `request_policy`, `allowed_networks`, `updates`, ...), opaque to the registry.

use azlin_keys::Span;
use azlin_regbase::BoundError;

use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;

/// The longest [`PolicyRest`], in bytes.
pub const POLICY_REST_MAX_LEN: usize = 4 * 1024;

closed_enum! {
    /// How a device is approved (planning/architecture.md section 5.10 `device_approval`: "self /
    /// self / self or quorum / self or quorum").
    ///
    /// Caller: S9c (a quorum enrollment on a `self` policy is refused).
    DeviceApproval, "device approval", {
        /// The person's own device approves.
        SelfOnly = 0 => "self",
        /// The person's own device, or a quorum of admins.
        SelfOrQuorum = 1 => "self_or_quorum",
    }
}

closed_enum! {
    /// How much the audit log records (planning/architecture.md section 5.10 `audit_level`: none,
    /// admin, access_summary, access_full).
    ///
    /// Caller: the audit units (S16a) through the glue.
    AuditLevel, "audit level", {
        /// Nothing.
        None = 0 => "none",
        /// Administrative actions.
        Admin = 1 => "admin",
        /// Administrative actions and a summary of access.
        AccessSummary = 2 => "access_summary",
        /// Administrative actions and every access.
        AccessFull = 3 => "access_full",
    }
}

closed_enum! {
    /// Whether sharing outside the workspace is allowed (planning/architecture.md section 5.10
    /// `external_sharing`: "allowed / allowed / allowed / same workspace only").
    ///
    /// Caller: the links units (S16c) through the glue.
    ExternalSharing, "external sharing", {
        /// Sharing outside the workspace is allowed.
        Allowed = 0 => "allowed",
        /// Sharing stays inside the workspace.
        SameWorkspaceOnly = 1 => "same_workspace_only",
    }
}

canon_struct! {
    /// The fields of the account policy the registry reads (planning/architecture.md section
    /// 5.10). Plain data: the defaults per kind are azlin-policy's table, never this crate's.
    ///
    /// Caller: `AccountRow::policy`; S9b (`credential_ttl`, `sso_required`, `sso_max_age`), S9c
    /// (`enroll_hold`, `max_devices_per_member`, `device_approval`); the others by the glue.
    pub struct PolicyCore {
        /// How long a credential lives (`credential_ttl_s`).
        pub credential_ttl: Span,
        /// Who may approve a new device.
        pub device_approval: DeviceApproval,
        /// How many devices a member may have (at most 255).
        pub max_devices_per_member: u8,
        /// Whether new members are escrow-recoverable by default.
        pub managed_default: bool,
        /// Whether a refresh needs a single sign-on attestation.
        pub sso_required: bool,
        /// How old an attestation may be (`sso_max_age_s`); `None`: no limit.
        pub sso_max_age: Option<Span>,
        /// The hold of an enrollment without the person's own device (`enroll_hold_s`).
        pub enroll_hold: Span,
        /// Whether recovery by passkey is on.
        pub passkey_recovery: bool,
        /// How long an escrow open waits for an active member (`escrow_open_wait_s`).
        pub escrow_open_wait: Span,
        /// What the audit log records.
        pub audit_level: AuditLevel,
        /// How many admins an admin change, a policy change or an escrow open needs.
        pub admin_quorum: u8,
        /// Whether the browser may be used as a device (`browser_devices`).
        pub browser_devices: bool,
        /// Whether sharing outside the workspace is allowed.
        pub external_sharing: ExternalSharing,
    }
}

/// The canonical bytes of the policy fields that other units own: `link_policy`,
/// `request_policy`, `allowed_networks`, `updates` (planning/architecture.md section 5.10). The
/// registry stores them and never reads them; at most [`POLICY_REST_MAX_LEN`] bytes, which may be
/// none. `Debug` prints the length only.
///
/// Caller: `AccountPolicy::rest`; the glue of S9-int and the units S16/S17.
#[derive(Clone, PartialEq, Eq)]
pub struct PolicyRest(Vec<u8>);

impl PolicyRest {
    /// No bytes.
    pub const fn empty() -> PolicyRest {
        PolicyRest(Vec::new())
    }

    /// The bytes; refused above [`POLICY_REST_MAX_LEN`] (never truncated).
    pub fn new(bytes: Vec<u8>) -> Result<PolicyRest, BoundError> {
        if bytes.len() > POLICY_REST_MAX_LEN {
            return Err(BoundError::TooLong {
                what: "PolicyRest",
                len: bytes.len(),
                max: POLICY_REST_MAX_LEN,
            });
        }
        Ok(PolicyRest(bytes))
    }

    /// The bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// The length only.
impl core::fmt::Debug for PolicyRest {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "PolicyRest(len {})", self.0.len())
    }
}

impl Canon for PolicyRest {
    fn put(&self, w: &mut Writer) {
        w.blob(&self.0);
    }

    fn get(r: &mut Reader<'_>) -> Result<PolicyRest, CanonError> {
        PolicyRest::new(r.blob(POLICY_REST_MAX_LEN)?.to_vec())
            .map_err(|_| CanonError::BadValue("PolicyRest"))
    }
}

canon_struct! {
    /// The account policy: the fields the registry reads and the bytes of the fields other units
    /// own (planning/architecture.md section 5.10). A new epoch (`policy_epoch` of the account)
    /// invalidates credentials.
    ///
    /// Caller: `AccountRow::policy` (S9a), S9b, S9c, S9d (policy changes), S9i.
    pub struct AccountPolicy {
        /// The fields the registry reads.
        pub core: PolicyCore,
        /// The fields other units own, as canonical bytes.
        pub rest: PolicyRest,
    }
}
