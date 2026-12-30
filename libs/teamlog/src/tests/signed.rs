//! `SignedKit`: a team log whose entries are made, signed, checked and applied through the production
//! functions (`entry_bytes`, `settle`, `verify_signatures`, `admit`, `apply`). The tests of the check build their
//! universes and their entries with it, so that every test enters through the function production calls. Two
//! things are cheaper than in production: a signature is a hash (`azlin_seams::FakeSets`), and the keys are made
//! from numbers.
//!
//! Device number `n` has the keys `keys(n)`, and so has member number `n + 100`. The passkey of member `n` is
//! `passkey(n)`, and it stands in his list from the moment on in which he comes to the account. Every entry has the
//! answers of the passkeys of all members who signed it, as if each of them had put a finger on it. A test about
//! an entry that nobody saw takes them away with [`unseen`].
//!
//! Every reader binds the typed fields of an entry to its signed bytes. A test that wants a validly signed entry
//! at another position, of another epoch, for another account or with another claimed time asks for it with a
//! [`Shape`] (`entry_shaped`, `reshape`: the entry is encoded and signed again); a test that wants an entry whose
//! typed field differs from its signed bytes changes the field of the `RawEntry` afterwards.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use azlin_policy::AdminQuorum;
use azlin_regbase::{
    CosignedBy, PasskeyDocument, PasskeyProof, PasskeySignature, SignerPublic, Way,
};
use azlin_seams::{
    AccountId, AccountKind, ChainSeq, FakeSets, Hash48, MemberKind, RestoreEpoch, Span, Stamp,
};
use azul_crypto::compat::{es256_signature_to_der, sha256};

use super::kit::{
    account, along, at, delegate_key, device, device_add_op, genesis_op, group, key, keys, member,
    passkey, passkey_id, passkeys_op,
};
use crate::admit::{admit, Refusal};
use crate::apply::{apply, Admitted};
use crate::authority::{row, Person, PersonRule};
use crate::codec::{entry_bytes, EntryCodec};
use crate::decode::DecodedEntry;
use crate::devices::PublicKeys;
use crate::effects::Effects;
use crate::hash::entry_hash;
use crate::invite::invite_hash;
use crate::ops::{names_hash, InviteSecret, Op};
use crate::passkeys::PasskeyParty;
use crate::proposal::{RawEntry, Signer, TrustedKeys};
use crate::roles::needs_scope;
use crate::roles::Role;
use crate::settle::settle;
use crate::state::TeamState;
use crate::verify::verify_signatures;

/// The payments service's public key in the tests.
pub(crate) fn payments_key() -> SignerPublic {
    delegate_key(0xFA)
}

/// The keys of device number `n`.
pub(crate) fn dkeys(n: u8) -> PublicKeys {
    keys(n)
}

/// The domain that the passkeys of the tests are made for.
pub(crate) const PASSKEYS_OF: &str = "azlin.io";
/// The program that asks them.
pub(crate) const ASKS: &str = "https://workspace.azlin.io";

/// What the check trusts from outside the log: the payments key, and our passkeys.
pub(crate) fn trusted() -> TrustedKeys {
    TrustedKeys::new(vec![payments_key()]).with_passkeys_of(party())
}

/// For whom the passkeys of the tests are made.
pub(crate) fn party() -> PasskeyParty {
    PasskeyParty::of_our_apps()
}

/// A signature of `preimage` by the key number `n`.
pub(crate) fn sign_with(n: u8, preimage: &[u8]) -> Vec<u8> {
    sign_as(&delegate_key(n), preimage)
}

/// A signature of `preimage` by whoever has this key.
pub(crate) fn sign_as(key: &SignerPublic, preimage: &[u8]) -> Vec<u8> {
    FakeSets::sign(key.keys(), preimage)
}

/// The person was there and moved a finger; the chip saw which person it was.
pub(crate) const VERIFIED: u8 = 0x05;
/// The person was there, and the chip did not look who it was.
pub(crate) const ONLY_PRESENT: u8 = 0x01;

/// What the passkey of member `n` answers when `asks` asks it about `entry` for the domain `name`.
pub(crate) fn answer(n: u8, entry: &Hash48, name: &str, asks: &str, chip_says: u8) -> PasskeyProof {
    let client = format!(
        r#"{{"type":"webauthn.get","challenge":"{}","origin":"{asks}","crossOrigin":false}}"#,
        base64url(entry.as_bytes())
    )
    .into_bytes();
    let mut chip = sha256(name.as_bytes()).to_vec();
    chip.push(chip_says);
    chip.extend_from_slice(&0u32.to_be_bytes());
    let signed = [chip.as_slice(), &sha256(&client)].concat();
    let raw = passkey(n).sign(&signed).expect("a signature");
    let signature = es256_signature_to_der(&raw).expect("64 bytes");
    PasskeyProof {
        passkey: passkey_id(n),
        client_data: PasskeyDocument::new(client).expect("a short document"),
        authenticator_data: PasskeyDocument::new(chip).expect("a short document"),
        signature: PasskeySignature::new(signature).expect("a short signature"),
    }
}

/// The good answer of the passkey of member `n` about this entry.
pub(crate) fn yes_of(n: u8, entry: &RawEntry) -> PasskeyProof {
    answer(n, &entry.hash, PASSKEYS_OF, ASKS, VERIFIED)
}

/// The same entry, seen by these members and by nobody else.
pub(crate) fn seen_by(entry: RawEntry, members: &[u8]) -> RawEntry {
    let passkeys = members.iter().map(|n| yes_of(*n, &entry)).collect();
    RawEntry { passkeys, ..entry }
}

/// The same entry, and nobody used a passkey for it.
pub(crate) fn unseen(entry: RawEntry) -> RawEntry {
    seen_by(entry, &[])
}

/// The time of the signed head of a log with these stamps: the one of its newest entry.
pub(crate) fn newest(stamps: &[Stamp]) -> Stamp {
    stamps.iter().copied().max().unwrap_or(Stamp::EPOCH)
}

/// Bytes as the browser writes them into its document. The hash of an entry has 48 bytes, so no sign is left
/// over at the end.
fn base64url(bytes: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    assert_eq!(bytes.len() % 3, 0, "whole groups of three bytes");
    let mut text = String::new();
    for group in bytes.chunks(3) {
        let number = group
            .iter()
            .fold(0usize, |all, b| all << 8 | usize::from(*b));
        for shift in [18, 12, 6, 0] {
            text.push(char::from(SIGNS[number >> shift & 63]));
        }
    }
    text
}

/// The `member_invite` of member `n` with the invite secret `[n; 32]`, into `groups`.
pub(crate) fn invite_op(n: u8, groups: &[u8]) -> Op {
    Op::MemberInvite {
        member: member(n),
        kind: MemberKind::Person,
        role: Role::Member,
        invite_hash: invite_hash(&InviteSecret([n; 32])),
        groups: groups.iter().map(|g| group(*g)).collect(),
        app: None,
    }
}

/// The `member_join` of member `n` with device `n` and the invite secret `[secret; 32]`.
pub(crate) fn join_op(n: u8, secret: u8) -> Op {
    Op::MemberJoin {
        member: member(n),
        device: device(n),
        member_keys: dkeys(n.wrapping_add(150)),
        device_keys: dkeys(n),
        secret: InviteSecret([secret; 32]),
    }
}

/// The signed fields a test wants other than the kit would give: the position, the claimed time, the
/// restore epoch and the account. `None` keeps the default (`entry_shaped`: the next position of the kit's
/// chain, its stamp, the chain's floor, this account; `reshape`: the entry's own).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Shape {
    pub(crate) account: Option<AccountId>,
    pub(crate) seq: Option<ChainSeq>,
    pub(crate) prev: Option<Hash48>,
    pub(crate) at: Option<Stamp>,
    pub(crate) epoch: Option<RestoreEpoch>,
}

/// A team log under test.
#[derive(Clone)]
pub(crate) struct SignedKit {
    pub(crate) state: TeamState,
    /// The entries admitted so far, with the leader's stamp of each: what a device replays.
    pub(crate) log: Vec<(RawEntry, Stamp)>,
    now: u64,
}

impl SignedKit {
    /// The account of the tests, whose log has no entry yet.
    pub(crate) fn empty() -> SignedKit {
        SignedKit {
            state: TeamState::empty(account()),
            log: Vec::new(),
            now: 1_000,
        }
    }

    /// The reader of the signed bytes.
    pub(crate) fn decoder(&self) -> &'static EntryCodec {
        &EntryCodec
    }

    /// An account of this kind: the owner is member 1 with device 1, and in the same change comes the first list
    /// of his passkeys.
    pub(crate) fn new(kind: AccountKind) -> SignedKit {
        let mut kit = SignedKit::empty();
        kit.must(1, genesis_op(kind));
        kit.first_passkey(1);
        kit
    }

    /// The next entry of the same change, signed by device `device_n`: it has the stamp of the entry before.
    pub(crate) fn in_the_same_change(&mut self, device_n: u8, op: Op) -> Effects {
        self.now -= 10;
        let entry = self.entry_by(device_n, &[], op);
        self.must_push(entry)
    }

    /// The first list of the passkeys of member `n`, who came with the entry before, signed by his device `n` in
    /// the same change.
    fn first_passkey(&mut self, n: u8) {
        self.in_the_same_change(n, passkeys_op(n, &[n]));
    }

    /// The leader's stamp of the next entry.
    pub(crate) fn stamp(&self) -> Stamp {
        at(self.now + 10)
    }

    /// Moves the leader's clock forward by `secs` (the next entry is stamped that much later).
    pub(crate) fn advance(&mut self, secs: u64) {
        self.now += secs;
    }

    /// The state at the stamp of the next entry: every order whose wait is over by then counts.
    pub(crate) fn settled(&self) -> TeamState {
        let mut state = self.state.clone();
        settle(&mut state, self.stamp());
        state
    }

    /// The next entry of the log, signed: valid in every part. `cosigners` are device numbers.
    pub(crate) fn entry(
        &self,
        signer: Signer,
        op: Op,
        cosigners: &[u8],
        sealed: Option<Vec<u8>>,
    ) -> RawEntry {
        self.entry_shaped(signer, op, cosigners, sealed, Shape::default())
    }

    /// An entry signed in every part, with the signed fields of `shape` in place of the kit's defaults
    /// (the next position, the kit's stamp, the chain's restore epoch, this account): what an honest
    /// device would have signed, had it believed the chain to be elsewhere.
    pub(crate) fn entry_shaped(
        &self,
        signer: Signer,
        op: Op,
        cosigners: &[u8],
        sealed: Option<Vec<u8>>,
        shape: Shape,
    ) -> RawEntry {
        let (seq, prev) = match self.state.head() {
            Some(head) => (head.seq.next().expect("a short log"), head.hash),
            None => (ChainSeq::MIN, Hash48::ZERO),
        };
        let signed = DecodedEntry {
            account: shape.account.unwrap_or_else(|| self.state.account()),
            seq: shape.seq.unwrap_or(seq),
            prev: shape.prev.unwrap_or(prev),
            at: shape.at.unwrap_or_else(|| self.stamp()),
            epoch: shape.epoch.unwrap_or_else(|| self.state.tip().epoch()),
            signer,
            op,
            names: sealed.as_deref().map(names_hash),
        };
        self.build(signed, cosigners, sealed)
    }

    /// The same entry with other signed fields, signed again by the same signer and cosigners: the
    /// fields of `shape` replace the entry's own. (The typed fields and the signed bytes agree: this is
    /// an entry some honest device could have made, not a forgery.)
    pub(crate) fn reshape(&self, entry: &RawEntry, shape: Shape) -> RawEntry {
        let cosigners: Vec<u8> = entry
            .cosigs
            .iter()
            .map(|(by, _)| match by {
                CosignedBy::Device { device } => device.as_bytes()[0],
                CosignedBy::Recovery { .. } => panic!("no test signs this one again"),
            })
            .collect();
        let signed = DecodedEntry {
            account: shape.account.unwrap_or(entry.account),
            seq: shape.seq.unwrap_or(entry.seq),
            prev: shape.prev.unwrap_or(entry.prev),
            at: shape.at.unwrap_or(entry.at),
            epoch: shape.epoch.unwrap_or(entry.epoch),
            signer: entry.signer,
            op: entry.op.clone(),
            names: entry.names,
        };
        self.build(signed, &cosigners, entry.sealed.clone())
    }

    /// Encodes the signed fields and signs them, with the passkeys of everybody who signs and has one.
    fn build(&self, signed: DecodedEntry, cosigners: &[u8], sealed: Option<Vec<u8>>) -> RawEntry {
        let preimage = entry_bytes(&signed).expect("a short entry");
        let state = self.settled();
        let sig = match signed.signer {
            Signer::Device(device) => sign_with(device.as_bytes()[0], &preimage),
            Signer::DelegateKey(id) => {
                let key = (0..=u8::MAX).map(delegate_key).find(|key| key.id() == id);
                sign_as(&key.expect("a key with a number"), &preimage)
            }
            Signer::PaymentsKey => sign_as(&payments_key(), &preimage),
            Signer::Recovery { member, way } => sign_as(&way_key(&state, member, way), &preimage),
        };
        let cosigs = cosigners
            .iter()
            .map(|n| (along(*n), sign_with(*n, &preimage)))
            .collect();
        let entry = RawEntry {
            account: signed.account,
            seq: signed.seq,
            prev: signed.prev,
            hash: entry_hash(&preimage),
            at: signed.at,
            epoch: signed.epoch,
            signer: signed.signer,
            op: signed.op,
            names: signed.names,
            sig,
            cosigs,
            passkeys: Vec::new(),
            preimage,
            sealed,
        };
        let people = people_at_their_devices(&state, &entry);
        seen_by(entry, &people)
    }

    /// The same entry, signed along by a way back in of member `n`.
    pub(crate) fn with_way(&self, mut entry: RawEntry, n: u8, way: Way) -> RawEntry {
        let member = member(n);
        let key = way_key(&self.settled(), member, way);
        let by = CosignedBy::Recovery { member, way };
        entry.cosigs.push((by, sign_as(&key, &entry.preimage)));
        entry
    }

    /// An entry that a way back in of member `n` signs.
    pub(crate) fn entry_by_way(&self, n: u8, way: Way, op: Op) -> RawEntry {
        let signer = Signer::Recovery {
            member: member(n),
            way,
        };
        self.entry(signer, op, &[], None)
    }

    /// An entry signed by device `device_n` with `cosigners`.
    pub(crate) fn entry_by(&self, device_n: u8, cosigners: &[u8], op: Op) -> RawEntry {
        self.entry(Signer::Device(device(device_n)), op, cosigners, None)
    }

    /// The production check at the next stamp: `settle`, `verify_signatures`, `admit`. The kit stays as it is.
    pub(crate) fn check(&self, entry: &RawEntry) -> Result<Admitted, Refusal> {
        let state = self.settled();
        let proposal = verify_signatures(&state, entry, &FakeSets, &trusted(), self.decoder())?;
        admit(&state, &proposal, self.stamp())
    }

    /// Whether the entry would be admitted, and why not.
    pub(crate) fn verdict(&self, entry: &RawEntry) -> Result<(), Refusal> {
        self.check(entry).map(|_| ())
    }

    /// The check, and the apply when it holds: what the metadata group does with an entry.
    pub(crate) fn push(&mut self, entry: RawEntry) -> Result<Effects, Refusal> {
        let admitted = self.check(&entry)?;
        let stamp = self.stamp();
        settle(&mut self.state, stamp);
        let effects = apply(&mut self.state, admitted);
        assert!(effects.applied, "an admitted entry applies");
        self.now += 10;
        self.log.push((entry, stamp));
        Ok(effects)
    }

    /// An entry signed by device `device_n`, pushed.
    pub(crate) fn send(&mut self, device_n: u8, op: Op) -> Result<Effects, Refusal> {
        self.send_with(device_n, &[], op)
    }

    /// An entry signed by device `device_n` with `cosigners`, pushed.
    pub(crate) fn send_with(
        &mut self,
        device_n: u8,
        cosigners: &[u8],
        op: Op,
    ) -> Result<Effects, Refusal> {
        let entry = self.entry_by(device_n, cosigners, op);
        self.push(entry)
    }

    /// `send`, and the entry must be admitted.
    pub(crate) fn must(&mut self, device_n: u8, op: Op) {
        if let Err(why) = self.send(device_n, op.clone()) {
            panic!("expected {op:?} to be admitted, refused: {why}");
        }
    }

    /// `send_with`, and the entry must be admitted.
    pub(crate) fn must_with(&mut self, device_n: u8, cosigners: &[u8], op: Op) {
        if let Err(why) = self.send_with(device_n, cosigners, op.clone()) {
            panic!("expected {op:?} to be admitted, refused: {why}");
        }
    }

    /// The entry without the passkeys, pushed: a program sent it, and nobody was at the keyboard.
    pub(crate) fn send_unseen(&mut self, device_n: u8, op: Op) -> Result<Effects, Refusal> {
        let entry = unseen(self.entry_by(device_n, &[], op));
        self.push(entry)
    }

    /// `push`, and the entry must be admitted.
    pub(crate) fn must_push(&mut self, entry: RawEntry) -> Effects {
        let op = entry.op.clone();
        match self.push(entry) {
            Ok(effects) => effects,
            Err(why) => panic!("expected {op:?} to be admitted, refused: {why}"),
        }
    }

    /// Lets `wait` pass, and every order that waited until then counts.
    pub(crate) fn wait(&mut self, wait: Span) -> Effects {
        self.advance(wait.as_secs());
        let now = self.stamp();
        settle(&mut self.state, now)
    }

    /// Invites member `n` by the owner (device 1) and joins it with device `n`, cosigned by the owner's
    /// device, into `groups`; lists his passkey; then gives it `role` (with `scope` for a group admin or helpdesk member).
    /// The owner acts alone, so the account must have an admin quorum of 1 (a team account).
    pub(crate) fn enrol(&mut self, n: u8, role: Role, groups: &[u8], scope: Option<u8>) {
        self.must(1, invite_op(n, groups));
        let join = self.entry(Signer::Device(device(n)), join_op(n, n), &[1], None);
        self.push(join).expect("the join is admitted");
        self.first_passkey(n);
        if role != Role::Member {
            self.must(
                1,
                Op::MemberRole {
                    member: member(n),
                    role,
                    admin_scope: scope.map(group),
                },
            );
        }
    }

    /// Creates group `n` under group `parent` (or at the top) as the owner.
    pub(crate) fn make_group(&mut self, n: u8, parent: Option<u8>) {
        self.must(
            1,
            Op::GroupCreate {
                group: group(n),
                parent: parent.map(group),
            },
        );
    }

    /// The delegate key `n` signs.
    pub(crate) fn delegate_signer(n: u8) -> Signer {
        Signer::DelegateKey(key(n))
    }
}

/// Who of those who signed the entry has a passkey, by the numbers of the members. An order that asks for no
/// person has none, and in the first entry of a person there is no list yet.
fn people_at_their_devices(state: &TeamState, entry: &RawEntry) -> Vec<u8> {
    let rule = row(entry.op.name()).person;
    let comes = matches!(entry.op, Op::Genesis { .. } | Op::MemberJoin { .. });
    if rule == PersonRule::Always(Person::Never) || comes {
        return Vec::new();
    }
    let signer = match entry.signer {
        Signer::Device(device) => Some(device),
        Signer::DelegateKey(_) | Signer::PaymentsKey | Signer::Recovery { .. } => None,
    };
    let cosigners = entry.cosigs.iter().filter_map(|(by, _)| match by {
        CosignedBy::Device { device } => Some(*device),
        CosignedBy::Recovery { .. } => None,
    });
    let people: BTreeSet<u8> = signer
        .into_iter()
        .chain(cosigners)
        .filter_map(|device| state.member(&state.device(&device)?.member))
        .map(|member| (member, member.id.as_bytes()[0]))
        .filter(|(member, n)| member.passkeys.contains_key(&passkey_id(*n)))
        .map(|(_, n)| n)
        .collect();
    people.into_iter().collect()
}

/// The public key that checks what this way signs. A way that nobody has set up signs with a key that is in no log.
fn way_key(state: &TeamState, member: azlin_seams::MemberId, way: Way) -> SignerPublic {
    state
        .member(&member)
        .and_then(|found| found.recovery.as_ref()?.ways.get(&way))
        .map_or_else(|| delegate_key(0xFF), |keys| keys.sign.clone())
}

/// The six roles, from the highest to the lowest.
pub(crate) const ROLES: [Role; 6] = [
    Role::Owner,
    Role::Admin,
    Role::GroupAdmin,
    Role::Helpdesk,
    Role::Member,
    Role::Guest,
];

/// The member number of the actor with this role in `universe`: owner 1, admin 3, group admin 5,
/// helpdesk 6, member 7, guest 8 (its device has the same number).
pub(crate) fn actor_of(role: Role) -> u8 {
    match role {
        Role::Owner => 1,
        Role::Admin => 3,
        Role::GroupAdmin => 5,
        Role::Helpdesk => 6,
        Role::Member => 7,
        Role::Guest => 8,
    }
}

/// The member number of the subject with this role: in the scope of the group admin and of helpdesk
/// (in group 3, below group 2) when `in_scope`, outside it (in group 4) otherwise.
pub(crate) fn subject_of(role: Role, in_scope: bool) -> u8 {
    let index = ROLES.iter().position(|r| *r == role).expect("a role") as u8;
    if in_scope {
        20 + index
    } else {
        30 + index
    }
}

/// The universe of the authority matrix: a team account (so the owner can build it alone) whose admin
/// quorum is then raised to 2, with
///
/// - groups 1 (top) > 2 > 3, and 4 beside 2 under 1;
/// - the actors: owner 1 (devices 1 and 11), owner 2, admins 3 and 4, group admin 5 and helpdesk 6 (scope
///   group 2, members of it), member 7 and guest 8 (in group 3);
/// - a subject of every role in the scope of the group admin (numbers 20 to 25, in group 3) and one
///   outside it (30 to 35, in group 4), group admins and helpdesk with the scope of their own group;
/// - member 40, who belongs to no group;
/// - every member managed (its own device confirmed).
///
/// Eight days have passed since, so the new owners and admins count against everybody.
pub(crate) fn universe() -> SignedKit {
    static MADE: OnceLock<SignedKit> = OnceLock::new();
    MADE.get_or_init(make_universe).clone()
}

fn make_universe() -> SignedKit {
    let mut kit = SignedKit::new(AccountKind::Team);
    kit.make_group(1, None);
    kit.make_group(2, Some(1));
    kit.make_group(3, Some(2));
    kit.make_group(4, Some(1));
    kit.must(1, device_add_op(1, 11));
    kit.enrol(2, Role::Owner, &[], None);
    kit.enrol(3, Role::Admin, &[], None);
    kit.enrol(4, Role::Admin, &[], None);
    kit.enrol(5, Role::GroupAdmin, &[2], Some(2));
    kit.enrol(6, Role::Helpdesk, &[2], Some(2));
    kit.enrol(7, Role::Member, &[3], None);
    kit.enrol(8, Role::Guest, &[3], None);
    for role in ROLES {
        let scope_in = if needs_scope(role) { Some(3) } else { None };
        let scope_out = if needs_scope(role) { Some(4) } else { None };
        kit.enrol(subject_of(role, true), role, &[3], scope_in);
        kit.enrol(subject_of(role, false), role, &[4], scope_out);
    }
    kit.enrol(40, Role::Member, &[], None);
    // Every member is managed: the member's own device confirms (the owner's second device for the owner).
    let members: Vec<u8> = (1..=8u8)
        .chain(20..=25)
        .chain(30..=35)
        .chain([40])
        .collect();
    for n in members {
        let confirm = if n == 1 { 11 } else { n };
        kit.must_with(
            1,
            &[confirm],
            Op::MemberManaged {
                member: member(n),
                managed: true,
            },
        );
    }
    kit.must(
        1,
        Op::AdminQuorumSet {
            quorum: AdminQuorum::TWO,
        },
    );
    kit.wait(Span::days(8));
    kit
}
