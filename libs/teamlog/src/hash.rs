//! The hashes of the team log: the canonical `state_hash` of a `TeamState` and the hash of an entry
//! (planning/architecture.md section 5.9 "Checkpoints: every 1,000 entries, and monthly, the group
//! records a checkpoint (the log's head and a hash of the registry state it produced)"; build unit S17,
//! lane W1-S17c1).
//!
//! [`TeamState::state_hash`] is SHA-384 (`azlin_seams::hash48` under [`STATE_HASH_DOMAIN`]) of a
//! canonical encoding of EVERY field of the state but one, written below in the order of the fields. The
//! one is `past`, which says how the team stood at earlier places. For a device that has read every entry it
//! follows from the same entries as the head, and the head is hashed. It does not for a state that was
//! fetched for a checkpoint: this hash says nothing about a `past` that comes with it, and nobody has signed
//! that one. The encoding is independent of the order members, devices and groups were inserted in, because
//! every collection of the state is ordered and the encoding walks it in that order. It is self-delimiting
//! (a count before every collection, a length before every byte string, a tag before every optional or
//! variant), so two states that differ in a hashed field never encode to the same bytes. A field that is
//! added to a structure of the state and is not written here does not compile: every encoder destructures
//! its structure with ALL its fields named.
//!
//! The device that verifies a chain from a checkpoint (planning/architecture.md section 5.9) fetches
//! the state the checkpoint's `state_hash` names and compares: the checkpoint is the group's claim,
//! this hash is the device's own replay.

use azlin_policy::{
    LinkPolicy, LinkPolicyPatch, Policy, PolicyPatch, RequestPolicy, RequestPolicyPatch,
};
use azlin_regbase::{ClientVersion, CosignedBy, Place, Way};
use azlin_seams::{hash48, Hash48};

use crate::apply::Actor;
use crate::carry::{Row, What, Whom};
use crate::devices::{Device, DeviceState, PublicKeys};
use crate::groups::{Group, Groups};
use crate::members::{AppSpec, Away, InRole, Invite, KeyStands, LogMoment, Member, WaySet};
use crate::ops::{NameOf, Names, NextGroupKey, WayKeys};
use crate::state::{Delegation, EntitlementFacts, Life, PendingOpen, RefusedKey, TeamState};
use crate::waiting::Waiting;

/// The domain of the state hash: a domain string no other hash of the engine uses.
///
/// Implements planning/architecture.md section 2.5 (each structure has its own domain string) and
/// section 5.9 (a hash of the registry state). The string is a hash domain, not a signature domain:
/// drift row of lane W1-S17c.
///
/// Caller: `TeamState::state_hash`.
pub const STATE_HASH_DOMAIN: &str = "azlin-teamlog-state-v1";

/// The domain of the hash of an entry: the hash a chain's `prev` names and `hash` carries.
///
/// Implements planning/architecture.md section 5.9 (hash-chained: each entry names its predecessor)
/// and section 2.5 (each structure has its own domain string). A hash domain, not a signature domain:
/// drift row of lane W1-S17c; the golden vectors of the glue (S5) fix the bytes it hashes.
///
/// Caller: `entry_hash`.
pub const ENTRY_HASH_DOMAIN: &str = "azlin-teamlog-entry-v1";

/// The hash of an entry: SHA-384 of its `preimage` under [`ENTRY_HASH_DOMAIN`]. The preimage is the
/// byte string every signature of the entry covers (`domain || 0x00 || canonical bytes`, built by the
/// glue), so a signature over the preimage is a signature over this hash.
///
/// Implements planning/architecture.md section 5.9 ("every entry is signed by a device"; "an entry
/// that fails its hash or signature check is fetched again from another voter").
///
/// Caller: `verify::verify_signatures` (the copy is intact when its hash is the hash of its
/// preimage), the glue and the tests that build entries.
pub fn entry_hash(preimage: &[u8]) -> Hash48 {
    hash48(ENTRY_HASH_DOMAIN, &[preimage])
}

/// A writer of the canonical encoding.
struct Enc(Vec<u8>);

impl Enc {
    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    fn bool(&mut self, value: bool) {
        self.0.push(u8::from(value));
    }

    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    /// A count: the number of items of a collection that follows.
    fn count(&mut self, value: usize) {
        // A `usize` fits a `u64` on every target this engine builds for.
        self.u64(value as u64);
    }

    /// Bytes of a fixed size that the type fixes (an id, a key, a hash).
    fn raw(&mut self, value: &[u8]) {
        self.0.extend_from_slice(value);
    }

    /// Bytes of any size: the length first.
    fn bytes(&mut self, value: &[u8]) {
        self.count(value.len());
        self.raw(value);
    }

    fn str(&mut self, value: &str) {
        self.bytes(value.as_bytes());
    }

    /// An optional value: a tag, then the value when there is one.
    fn opt<T>(&mut self, value: Option<T>, write: impl FnOnce(&mut Enc, T)) {
        match value {
            None => self.u8(0),
            Some(inner) => {
                self.u8(1);
                write(self, inner);
            }
        }
    }
}

fn span_opt(enc: &mut Enc, value: Option<azlin_seams::Span>) {
    enc.opt(value, |enc, span| enc.u64(span.as_secs()));
}

fn keys(enc: &mut Enc, value: &PublicKeys) {
    enc.bytes(&value.columns().to_bytes());
}

fn way_number(way: Way) -> u8 {
    match way {
        Way::Code => 1,
        Way::Contacts => 2,
    }
}

fn since_when(enc: &mut Enc, value: InRole) {
    match value {
        InRole::FromTheStart => enc.u8(0),
        InRole::Since(at) => {
            enc.u8(1);
            enc.u64(at.as_secs());
        }
    }
}

fn member(enc: &mut Enc, value: &Member) {
    let Member {
        id,
        kind,
        role,
        admin_scope,
        managed,
        state,
        keys: member_keys,
        key_epoch,
        key_seq,
        key_stands,
        in_role,
        admin_since,
        role_from,
        passkeys,
        passkey_missed_until,
        recovery,
        invite,
        app,
        added_at,
        removed_at,
        out_from,
        out_at,
        away,
        locked_at,
        log_seq,
    } = value;
    enc.raw(id.as_bytes());
    enc.str(kind.as_str());
    enc.str(role.as_str());
    enc.opt(admin_scope.as_ref(), |enc, group| enc.raw(group.as_bytes()));
    enc.bool(*managed);
    enc.str(state.word());
    enc.opt(member_keys.as_ref(), keys);
    enc.u32(key_epoch.get());
    enc.u64(key_seq.get());
    match key_stands {
        KeyStands::InUse => enc.u8(0),
        KeyStands::Due { since } => {
            enc.u8(1);
            enc.u64(since.get());
        }
    }
    since_when(enc, *in_role);
    since_when(enc, *admin_since);
    enc.u64(role_from.get());
    enc.count(passkeys.len());
    for (id, key) in passkeys {
        enc.bytes(id.as_bytes());
        enc.bytes(key.as_bytes());
    }
    enc.opt(recovery.as_ref(), |enc, set| {
        let WaySet {
            number,
            ways,
            since,
            log_seq,
            barred,
        } = set;
        enc.u32(number.get());
        enc.count(ways.len());
        for (way, WayKeys { sign, seal }) in ways {
            enc.u8(way_number(*way));
            enc.bytes(&sign.to_bytes());
            enc.bytes(&seal.to_bytes());
        }
        enc.u64(since.as_secs());
        enc.u64(log_seq.get());
        enc.count(barred.len());
        for (way, until) in barred {
            enc.u8(way_number(*way));
            enc.u64(until.as_secs());
        }
    });
    enc.opt(invite.as_ref(), |enc, invite| {
        let Invite { hash, inviter } = invite;
        enc.raw(hash.as_bytes());
        enc.opt(inviter.as_ref(), |enc, member| enc.raw(member.as_bytes()));
    });
    enc.opt(app.as_ref(), |enc, app| {
        let AppSpec { scopes, expires_at } = app;
        enc.count(scopes.len());
        for scope in scopes {
            enc.str(scope.as_str());
        }
        enc.opt(*expires_at, |enc, at| enc.u64(at.as_secs()));
    });
    enc.u64(added_at.as_secs());
    enc.opt(*removed_at, |enc, at| enc.u64(at.as_secs()));
    enc.opt(*passkey_missed_until, |enc, at| enc.u64(at.as_secs()));
    enc.opt(*out_from, |enc, place| enc.u64(place.get()));
    enc.opt(*out_at, |enc, at| enc.u64(at.as_secs()));
    enc.count(away.len());
    for Away { from, to } in away {
        for LogMoment { place, at } in [from, to] {
            enc.u64(place.get());
            enc.u64(at.as_secs());
        }
    }
    enc.opt(*locked_at, |enc, at| enc.u64(at.as_secs()));
    enc.u64(log_seq.get());
}

/// The hash of the names and not the sealed names: a server can hold them back, and the state is the same.
fn names(enc: &mut Enc, value: Option<&Names>) {
    enc.opt(value, |enc, Names { hash, sealed: _ }| {
        enc.raw(hash.as_bytes());
    });
}

fn device(enc: &mut Enc, value: &Device) {
    let Device {
        id,
        member,
        keys: device_keys,
        state,
        enrolled_by,
        label,
        added_at,
        revoked_at,
        hold,
        out_from,
        log_seq,
    } = value;
    enc.raw(id.as_bytes());
    enc.raw(member.as_bytes());
    keys(enc, device_keys);
    match state {
        DeviceState::Pending { hold_until } => {
            enc.u8(0);
            enc.u64(hold_until.as_secs());
        }
        DeviceState::Active => enc.u8(1),
        DeviceState::Revoked => enc.u8(2),
    }
    enc.str(enrolled_by.word());
    names(enc, label.as_ref());
    enc.u64(added_at.as_secs());
    enc.opt(*revoked_at, |enc, at| enc.u64(at.as_secs()));
    enc.opt(*hold, |enc, at| enc.u64(at.as_secs()));
    enc.opt(*out_from, |enc, place| enc.u64(place.get()));
    enc.u64(log_seq.get());
}

fn group(enc: &mut Enc, value: &Group) {
    let Group {
        id,
        parent,
        name,
        log_seq,
    } = value;
    enc.raw(id.as_bytes());
    enc.opt(parent.as_ref(), |enc, parent| enc.raw(parent.as_bytes()));
    names(enc, name.as_ref());
    enc.u64(log_seq.get());
}

fn link_policy(enc: &mut Enc, value: &LinkPolicy) {
    let LinkPolicy {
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
    } = value;
    enc.str(makers.as_str());
    let classes = audiences.classes();
    enc.count(classes.len());
    for class in classes {
        enc.str(class.as_str());
    }
    span_opt(enc, *max_expiry);
    for flag in [
        password_for_anyone,
        force_preview_only,
        force_watermark,
        force_app_only,
        uploads,
        edit,
        comments,
        open_logs,
        slugs,
    ] {
        enc.bool(*flag);
    }
}

fn request_policy(enc: &mut Enc, value: &RequestPolicy) {
    let RequestPolicy {
        allowed,
        max_expiry,
        max_files,
        max_bytes,
    } = value;
    enc.bool(*allowed);
    span_opt(enc, *max_expiry);
    enc.u32(*max_files);
    enc.u64(max_bytes.get());
}

fn policy(enc: &mut Enc, value: &Policy) {
    let Policy {
        credential_ttl,
        device_approval,
        max_devices_per_member,
        managed_default,
        sso_required,
        sso_max_age,
        escrow_open_wait,
        audit_level,
        admin_quorum,
        link_policy: links,
        request_policy: requests,
        browser_devices,
        external_sharing,
        updates,
        padding,
        min_client,
    } = value;
    enc.u64(credential_ttl.as_secs());
    enc.str(device_approval.as_str());
    enc.u8(*max_devices_per_member);
    enc.str(managed_default.as_str());
    enc.bool(*sso_required);
    span_opt(enc, *sso_max_age);
    enc.u64(escrow_open_wait.as_secs());
    enc.str(audit_level.as_str());
    enc.u8(admin_quorum.get());
    link_policy(enc, links);
    request_policy(enc, requests);
    enc.bool(*browser_devices);
    enc.str(external_sharing.as_str());
    enc.str(updates.as_str());
    enc.str(padding.as_str());
    version(enc, *min_client);
}

fn version(enc: &mut Enc, value: ClientVersion) {
    for part in [value.major(), value.minor(), value.patch()] {
        enc.u32(u32::from(part));
    }
}

fn link_policy_patch(enc: &mut Enc, value: &LinkPolicyPatch) {
    let LinkPolicyPatch {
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
    } = value;
    enc.opt(*makers, |enc, word| enc.str(word.as_str()));
    enc.opt(audiences.as_ref(), |enc, set| {
        let classes = set.classes();
        enc.count(classes.len());
        for class in classes {
            enc.str(class.as_str());
        }
    });
    enc.opt(*max_expiry, span_opt);
    for flag in [
        password_for_anyone,
        force_preview_only,
        force_watermark,
        force_app_only,
        uploads,
        edit,
        comments,
        open_logs,
        slugs,
    ] {
        enc.opt(*flag, |enc, flag| enc.bool(flag));
    }
}

fn request_policy_patch(enc: &mut Enc, value: &RequestPolicyPatch) {
    let RequestPolicyPatch {
        allowed,
        max_expiry,
        max_files,
        max_bytes,
    } = value;
    enc.opt(*allowed, |enc, flag| enc.bool(flag));
    enc.opt(*max_expiry, span_opt);
    enc.opt(*max_files, |enc, files| enc.u32(files));
    enc.opt(*max_bytes, |enc, bytes| enc.u64(bytes.get()));
}

/// The canonical bytes of a policy patch: the encoding the state hash writes for the patch of a
/// group, with nothing before or after it. The same patch always gives the same bytes, and two
/// patches that differ in any field give different bytes. The registry keeps them in the policy row
/// of a group and reads none of them.
///
/// Implements planning/architecture.md section 5.3 (`reg_group_policy`) and section 5.9
/// (`policy_set`).
///
/// Caller: the registry glue (TEAMLOG-APPLY) for `RegistryDelta::GroupPolicy`.
pub fn policy_patch_bytes(patch: &PolicyPatch) -> Vec<u8> {
    let mut enc = Enc(Vec::new());
    policy_patch(&mut enc, patch);
    enc.0
}

fn policy_patch(enc: &mut Enc, value: &PolicyPatch) {
    let PolicyPatch {
        credential_ttl,
        device_approval,
        max_devices_per_member,
        managed_default,
        sso_required,
        sso_max_age,
        escrow_open_wait,
        audit_level,
        admin_quorum,
        link_policy: links,
        request_policy: requests,
        browser_devices,
        external_sharing,
        updates,
        padding,
        min_client,
    } = value;
    enc.opt(*credential_ttl, |enc, span| enc.u64(span.as_secs()));
    enc.opt(*device_approval, |enc, word| enc.str(word.as_str()));
    enc.opt(*max_devices_per_member, |enc, max| enc.u8(max));
    enc.opt(*managed_default, |enc, word| enc.str(word.as_str()));
    enc.opt(*sso_required, |enc, flag| enc.bool(flag));
    enc.opt(*sso_max_age, span_opt);
    enc.opt(*escrow_open_wait, |enc, span| enc.u64(span.as_secs()));
    enc.opt(*audit_level, |enc, word| enc.str(word.as_str()));
    enc.opt(*admin_quorum, |enc, quorum| enc.u8(quorum.get()));
    link_policy_patch(enc, links);
    request_policy_patch(enc, requests);
    enc.opt(*browser_devices, |enc, flag| enc.bool(flag));
    enc.opt(*external_sharing, |enc, word| enc.str(word.as_str()));
    enc.opt(*updates, |enc, word| enc.str(word.as_str()));
    enc.opt(*padding, |enc, word| enc.str(word.as_str()));
    enc.opt(*min_client, version);
}

fn delegation(enc: &mut Enc, value: &Delegation) {
    let Delegation {
        key,
        ops,
        expires,
        granted_by,
        granted_at,
        log_seq,
    } = value;
    enc.bytes(&key.to_bytes());
    enc.count(ops.len());
    for op in ops {
        enc.str(op.as_str());
    }
    enc.opt(*expires, |enc, at| enc.u64(at.as_secs()));
    enc.raw(granted_by.as_bytes());
    enc.u64(granted_at.as_secs());
    enc.u64(log_seq.get());
}

fn entitlement(enc: &mut Enc, value: &EntitlementFacts) {
    let EntitlementFacts {
        version,
        state,
        quota,
        seats,
        applied_at,
    } = value;
    enc.u64(version.0);
    enc.str(state.word());
    enc.u64(quota.get());
    enc.u32(*seats);
    enc.u64(applied_at.as_secs());
}

fn pending_open(enc: &mut Enc, value: &PendingOpen) {
    let PendingOpen {
        seq,
        member,
        reason,
        requested_at,
        ready_at,
        signers,
    } = value;
    enc.u64(seq.get());
    enc.raw(member.as_bytes());
    enc.str(reason.word());
    enc.u64(requested_at.as_secs());
    enc.opt(*ready_at, |enc, at| enc.u64(at.as_secs()));
    enc.count(signers.len());
    for signer in signers {
        enc.raw(signer.as_bytes());
    }
}

fn refused_key(enc: &mut Enc, value: &RefusedKey) {
    let RefusedKey {
        key,
        device,
        by,
        at,
        log_seq,
    } = value;
    enc.raw(key.as_bytes());
    enc.raw(device.as_bytes());
    enc.raw(by.as_bytes());
    enc.u64(at.as_secs());
    enc.u64(log_seq.get());
}

fn place_of(enc: &mut Enc, value: &Place) {
    let Place {
        seq,
        hash,
        restores,
    } = value;
    enc.u64(seq.get());
    enc.raw(hash.as_bytes());
    enc.u64(restores.get());
}

/// A row of the last day. Whether a carried order counts depends on it, so a server that leaves one out has another hash.
fn row_of_the_last_day(enc: &mut Enc, value: &Row) {
    let Row {
        place,
        at,
        what,
        about,
    } = value;
    place_of(enc, place);
    enc.u64(at.as_secs());
    match what {
        What::Entry { order } => {
            enc.u8(1);
            enc.raw(order.as_bytes());
        }
        What::WaitOver => enc.u8(2),
    }
    enc.count(about.len());
    for one in about {
        whom(enc, one);
    }
}

fn whom(enc: &mut Enc, value: &Whom) {
    match value {
        Whom::Member(id) => {
            enc.u8(1);
            enc.raw(id.as_bytes());
        }
        Whom::Device(id) => {
            enc.u8(2);
            enc.raw(id.as_bytes());
        }
        Whom::Group(id) => {
            enc.u8(3);
            enc.raw(id.as_bytes());
        }
        Whom::Rules => enc.u8(4),
        Whom::AuditKey => enc.u8(5),
        Whom::App(name) => {
            enc.u8(6);
            enc.str(name.as_str());
        }
        Whom::Account => enc.u8(7),
        Whom::Order(asked) => {
            enc.u8(8);
            enc.u64(asked.get());
        }
        Whom::Name(NameOf::Member { member }) => {
            enc.u8(9);
            enc.raw(member.as_bytes());
        }
        Whom::Name(NameOf::Device { device }) => {
            enc.u8(10);
            enc.raw(device.as_bytes());
        }
    }
}

/// The order itself stands in the entry, and the hash in the place says which entry.
fn waiting(enc: &mut Enc, value: &Waiting) {
    let Waiting {
        place,
        order: _,
        by,
        helpers,
        asked_at,
        counts_from,
        names: its_names,
    } = value;
    place_of(enc, place);
    match by {
        Actor::Device { device, member } => {
            enc.u8(1);
            enc.raw(device.as_bytes());
            enc.raw(member.as_bytes());
        }
        Actor::Recovery { member, way } => {
            enc.u8(2);
            enc.raw(member.as_bytes());
            enc.u8(way_number(*way));
        }
        Actor::Delegate(key) => {
            enc.u8(3);
            enc.raw(key.as_bytes());
        }
        Actor::Payments => enc.u8(4),
    }
    enc.count(helpers.len());
    for helper in helpers {
        match helper {
            CosignedBy::Device { device } => {
                enc.u8(1);
                enc.raw(device.as_bytes());
            }
            CosignedBy::Recovery { member, way } => {
                enc.u8(2);
                enc.raw(member.as_bytes());
                enc.u8(way_number(*way));
            }
        }
    }
    enc.u64(asked_at.as_secs());
    enc.u64(counts_from.as_secs());
    names(enc, its_names.as_ref());
}

/// The facts of the group ops that sit next to the table v0: the kind, state and end of a group, the
/// role and end of a membership. They are written only when there are any (after a tag), so a state
/// that no such entry has touched hashes exactly as it did before these ops existed.
fn group_facts(enc: &mut Enc, groups: &Groups) {
    if !groups.has_facts() {
        return;
    }
    enc.u8(1);
    let of_groups: Vec<_> = groups.facts_iter().collect();
    enc.count(of_groups.len());
    for (id, facts) in of_groups {
        enc.raw(id.as_bytes());
        enc.str(facts.kind.word());
        enc.str(facts.state.word());
        enc.opt(facts.end_to_show(), |enc, at| enc.u64(at.as_secs()));
    }
    let of_members: Vec<_> = groups.member_facts_iter().collect();
    enc.count(of_members.len());
    for ((group_id, member_id), facts) in of_members {
        enc.raw(group_id.as_bytes());
        enc.raw(member_id.as_bytes());
        enc.str(facts.role.word());
        enc.opt(facts.end_to_show(), |enc, at| enc.u64(at.as_secs()));
    }
}

impl TeamState {
    /// The canonical encoding of the whole state: every field, every collection in order. The
    /// `state_hash` is the hash of these bytes.
    ///
    /// Implements planning/architecture.md section 5.9 (a hash of the registry state).
    ///
    /// Caller: `TeamState::state_hash`, the tests.
    pub(crate) fn canonical_bytes(&self) -> Vec<u8> {
        let TeamState {
            account,
            life,
            genesis_hash,
            tip,
            members,
            devices,
            groups,
            policy: account_policy,
            group_patches,
            policy_epoch,
            delegations,
            escrow_pub,
            escrow_holders,
            audit_pub,
            names_key,
            entitlement: latest_entitlement,
            pending_opens,
            group_keys,
            refused_keys,
            waiting: orders_that_wait,
            last_day,
            // Not hashed: see the module documentation.
            past: _,
        } = self;
        let mut enc = Enc(Vec::new());
        enc.raw(account.as_bytes());
        match life {
            Life::Open => enc.u8(0),
            Life::Deleted { by, at } => {
                enc.u8(1);
                enc.u64(by.seq.get());
                enc.raw(by.hash.as_bytes());
                enc.u64(by.restores.get());
                enc.u64(at.as_secs());
            }
        }
        enc.opt(genesis_hash.as_ref(), |enc, hash| enc.raw(hash.as_bytes()));
        // The chain: the head (the chain id is the account's), the leader's stamp of the newest entry,
        // the restore epoch and the stamps of all entries.
        enc.opt(tip.head(), |enc, head| {
            enc.u64(head.seq.get());
            enc.raw(head.hash.as_bytes());
        });
        enc.opt(tip.last_at(), |enc, at| enc.u64(at.as_secs()));
        enc.u64(tip.epoch().get());
        enc.opt(tip.times(), |enc, times| enc.raw(times.as_bytes()));
        enc.count(members.len());
        for value in members.values() {
            member(&mut enc, value);
        }
        enc.count(devices.len());
        for value in devices.values() {
            device(&mut enc, value);
        }
        enc.count(groups.len());
        for value in groups.iter() {
            group(&mut enc, value);
        }
        let pairs = groups.membership_pairs();
        enc.count(pairs.len());
        for (group_id, member_id) in &pairs {
            enc.raw(group_id.as_bytes());
            enc.raw(member_id.as_bytes());
        }
        policy(&mut enc, account_policy);
        enc.count(group_patches.len());
        for (group_id, patch) in group_patches {
            enc.raw(group_id.as_bytes());
            policy_patch(&mut enc, patch);
        }
        enc.u32(policy_epoch.get());
        enc.count(delegations.len());
        for value in delegations.values() {
            delegation(&mut enc, value);
        }
        enc.opt(escrow_pub.as_ref(), |enc, key| enc.bytes(&key.to_bytes()));
        enc.count(escrow_holders.len());
        for holder in escrow_holders {
            enc.raw(holder.as_bytes());
        }
        enc.opt(audit_pub.as_ref(), |enc, key| enc.bytes(&key.to_bytes()));
        enc.opt(names_key.as_ref(), |enc, id| enc.raw(id.as_bytes()));
        enc.opt(latest_entitlement.as_ref(), entitlement);
        enc.count(pending_opens.len());
        for value in pending_opens.values() {
            pending_open(&mut enc, value);
        }
        enc.count(group_keys.len());
        for (group_id, NextGroupKey { epoch, public }) in group_keys {
            enc.raw(group_id.as_bytes());
            enc.u32(epoch.get());
            enc.bytes(&public.to_bytes());
        }
        enc.count(refused_keys.len());
        for value in refused_keys.values() {
            refused_key(&mut enc, value);
        }
        enc.count(orders_that_wait.len());
        for value in orders_that_wait.values() {
            waiting(&mut enc, value);
        }
        let rows = last_day.rows();
        enc.count(rows.len());
        for row in rows {
            row_of_the_last_day(&mut enc, row);
        }
        group_facts(&mut enc, groups);
        enc.0
    }

    /// The hash of the state: SHA-384 under [`STATE_HASH_DOMAIN`] of the canonical encoding. Equal for
    /// two states that hold the same facts, whatever order the facts were inserted in, and different
    /// for two states that differ in any field.
    ///
    /// Implements planning/architecture.md section 5.9 ("the group records a checkpoint (the log's head
    /// and a hash of the registry state it produced)").
    ///
    /// Caller: the registry glue (the checkpoint writer), `replay` tests
    /// (`replay_from_checkpoint_state_equals_from_genesis`), lane S47a (the final state hash).
    pub fn state_hash(&self) -> Hash48 {
        let bytes = self.canonical_bytes();
        hash48(STATE_HASH_DOMAIN, &[&bytes])
    }
}
