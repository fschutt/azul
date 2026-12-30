//! What the tests of the member list stand on: a team and a space in it, both made of signed entries that went through
//! the real checks. In the place of the real signatures there are hashes, and a sealed key is only its outside.

use std::collections::{BTreeMap, BTreeSet};

use azlin_contract::native::Verb;
use azlin_keys::envelope::Ctx;
use azlin_known::{Read, Why};
use azlin_seams::{
    signing_input, AccountId, AccountKind, ChainSeq, DeviceId, Epoch, FakeScheme, GroupId, Hash48,
    KeyId, MemberId, MemberKind, RestoreEpoch, SigAlg, SignatureVerifier, SpaceId, Stamp, UnixTime,
    VerifyError,
};
use azlin_space_log::{Author, EntryNumber, Home, LogPoint, UpTo};
use azlin_spaces::{
    entry_hash, Grantee, HistoryMode, Payer, RekeyReason, SpaceEntry, SpaceKind, SpaceOp,
    SpaceRole, SpaceState, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::{
    DecodedEntry, FakeDecoder, InviteSecret, Op, PublicKeys, RawEntry, Role, Signer, TeamState,
    TrustedKeys, TEAM_LOG_DOMAIN,
};
use azlin_wire::values::Envelope;
use azlin_wire::verbs::{WrapKind, WrappedKey};

use super::account::RootSpace;
use super::keys::{BadEnvelope, Envelopes, KeyRow, Outside, Recipients};
use super::{
    message_of, take, Asker, Facts, HeadMoves, Moved, Order, Outcome, Refused, Taken, With, Write,
};

/// Owner of the account and manager of the space.
pub const ALICE: u8 = 1;
pub const BOB: u8 = 2;
pub const CAROL: u8 = 3;
/// A member with no right in the space.
pub const DAVE: u8 = 4;
/// The group of Bob and Carol.
pub const SALES: u8 = 9;

pub const ACCOUNT: AccountId = AccountId::from_bytes([0xaa; 16]);
pub const SPACE: SpaceId = SpaceId::from_bytes([0x51; 16]);
pub const OTHER_SPACE: SpaceId = SpaceId::from_bytes([0x52; 16]);

pub fn at(seconds: u64) -> Stamp {
    UnixTime::from_secs(seconds)
}

pub fn member(n: u8) -> MemberId {
    MemberId::from_bytes([n; 16])
}

/// The laptop of a member.
pub fn device(n: u8) -> DeviceId {
    DeviceId::from_bytes([n; 16])
}

pub fn group(n: u8) -> GroupId {
    GroupId::from_bytes([n; 16])
}

pub fn person(n: u8) -> Grantee {
    Grantee::Member(member(n))
}

pub fn team_of(n: u8) -> Grantee {
    Grantee::Group(group(n))
}

pub fn epoch(n: u32) -> Epoch {
    Epoch::new(n).expect("a number from 1 on")
}

/// The laptop of a member, asking.
pub fn asks(n: u8) -> Asker {
    Asker {
        account: ACCOUNT,
        member: member(n),
        with: With::Device(device(n)),
    }
}

fn keys(n: u8) -> PublicKeys {
    let keys = PublicKeys::of_strong([0; 32], vec![0; 1_665], vec![n; PublicKeys::STRONG_LEN]);
    keys.expect("the bundle has the right length")
}

fn sign(n: u8, preimage: &[u8]) -> Vec<u8> {
    FakeScheme::sign(&KeyId::from_bytes([n; 32]), preimage)
}

/// A set of suite 3 is here the hash that [`FakeScheme`] signs with, made with the first 32 bytes of the bundle.
pub struct Sets;

impl SignatureVerifier for Sets {
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError> {
        match alg {
            SigAlg::Set(_) => {
                let key = public_key.get(..KeyId::LEN).ok_or(VerifyError::BadKey)?;
                FakeScheme.verify(SigAlg::Ed25519, key, preimage, sig)
            }
            // nobody here has a key of the old kind alone
            SigAlg::Ed25519 | SigAlg::MlDsa65 | SigAlg::EcdsaP256 => {
                Err(VerifyError::Unsupported(alg))
            }
        }
    }
}

/// The log of the team.
pub struct Team {
    pub state: TeamState,
    decoder: FakeDecoder,
}

impl Team {
    fn new() -> Team {
        let mut team = Team {
            state: TeamState::empty(ACCOUNT, AccountKind::Team),
            decoder: FakeDecoder::new(),
        };
        let genesis = Op::Genesis {
            owner: member(ALICE),
            device: device(ALICE),
            member_keys: keys(200 + ALICE),
            device_keys: keys(ALICE),
        };
        team.adds(ALICE, &[], genesis, 1_000);
        team
    }

    /// The next entry, signed by the laptop of `by`.
    pub fn adds(&mut self, by: u8, cosigners: &[u8], op: Op, now: u64) {
        let (seq, prev) = match self.state.head() {
            Some(head) => (head.seq.next().expect("a short log"), head.hash),
            None => (ChainSeq::MIN, Hash48::ZERO),
        };
        let signed = DecodedEntry {
            account: ACCOUNT,
            seq,
            prev,
            at: at(now),
            epoch: RestoreEpoch::ZERO,
            signer: Signer::Device(device(by)),
            op,
        };
        let text = format!("{signed:?}").into_bytes();
        self.decoder.register(text.clone(), signed.clone());
        let preimage = signing_input(&TEAM_LOG_DOMAIN, &text);
        let cosigs = cosigners.iter().map(|n| (device(*n), sign(*n, &preimage)));
        let entry = RawEntry {
            account: signed.account,
            seq: signed.seq,
            prev: signed.prev,
            hash: azlin_teamlog::entry_hash(&preimage),
            at: signed.at,
            epoch: signed.epoch,
            signer: signed.signer,
            op: signed.op,
            sig: sign(by, &preimage),
            cosigs: cosigs.collect(),
            assertions: Vec::new(),
            preimage: preimage.clone(),
            sealed: None,
        };
        let trusted = TrustedKeys::new(Vec::new());
        let before = self.state.clone();
        let after =
            azlin_teamlog::replay(before, &[entry], &Sets, &trusted, &self.decoder, &[at(now)], at(now));
        self.state = after.expect("the entry of the team log is right");
    }

    pub fn joins(&mut self, n: u8, now: u64) {
        let secret = InviteSecret([n; 32]);
        let invite = Op::MemberInvite {
            member: member(n),
            kind: MemberKind::Person,
            role: Role::Member,
            invite_hash: azlin_teamlog::invite_hash(&secret),
            groups: BTreeSet::new(),
            app: None,
        };
        self.adds(ALICE, &[], invite, now);
        let join = Op::MemberJoin {
            member: member(n),
            device: device(n),
            member_keys: keys(200 + n),
            device_keys: keys(n),
            secret,
        };
        self.adds(n, &[ALICE], join, now);
    }

    pub fn puts(&mut self, n: u8, into: u8, present: bool, now: u64) {
        let op = Op::GroupMember {
            group: group(into),
            member: member(n),
            present,
        };
        self.adds(ALICE, &[], op, now);
    }

    pub fn leaves(&mut self, n: u8, now: u64) {
        self.adds(ALICE, &[], Op::MemberRemove { member: member(n) }, now);
    }

    pub fn place(&self) -> ChainSeq {
        self.state.head().expect("a genesis").seq
    }
}

/// The public keys of everybody. A test takes one away or makes it unreadable.
#[derive(Default)]
pub struct Book {
    pub none: BTreeSet<Grantee>,
    pub unreadable: BTreeSet<Grantee>,
}

/// The public key to which something for somebody is wrapped.
pub fn key_id(of: &Grantee) -> KeyId {
    let (first, second) = match of {
        Grantee::Member(member) => (1, *member.as_bytes()),
        Grantee::Group(group) => (2, *group.as_bytes()),
        Grantee::External { member, .. } => (3, *member.as_bytes()),
        Grantee::Capability(_) => (4, [0; 16]),
    };
    let mut bytes = [first; KeyId::LEN];
    bytes[1..17].copy_from_slice(&second);
    KeyId::from_bytes(bytes)
}

impl Recipients for Book {
    fn key_of(&self, to: &Grantee) -> Read<KeyId> {
        if self.unreadable.contains(to) {
            Read::NotKnown(Why::NoAnswer)
        } else if self.none.contains(to) {
            Read::NotThere
        } else {
            Read::Known(key_id(to))
        }
    }
}

/// A sealed key of the tests: whether its signature holds, who signed it, to whom it is, and what it is.
pub fn sealed(holds: bool, outside: &Outside) -> Envelope {
    let mut bytes = vec![u8::from(holds)];
    bytes.extend(outside.signer.as_bytes());
    bytes.extend(outside.recipient.as_bytes());
    bytes.extend(outside.about.as_str().as_bytes());
    Envelope::new(bytes).expect("not empty and not long")
}

pub struct Outsides;

impl Envelopes for Outsides {
    fn outside(&self, envelope: &[u8], _at: Stamp) -> Result<Outside, BadEnvelope> {
        let form = || BadEnvelope::Form;
        let (holds, rest) = envelope.split_first().ok_or_else(form)?;
        let (signer, rest) = rest.split_first_chunk::<16>().ok_or_else(form)?;
        let (recipient, about) = rest.split_first_chunk::<32>().ok_or_else(form)?;
        let about = std::str::from_utf8(about).map_err(|_| BadEnvelope::Form)?;
        if *holds != 1 {
            return Err(BadEnvelope::Signature);
        }
        Ok(Outside {
            signer: DeviceId::from_bytes(*signer),
            about: Ctx::parse(about).map_err(|_| BadEnvelope::Form)?,
            recipient: KeyId::from_bytes(*recipient),
        })
    }
}

/// Key `number` of the space, wrapped to somebody by the laptop of `by`.
pub fn key_for(by: u8, to: &Grantee, number: u32) -> WrappedKey {
    let outside = Outside {
        signer: device(by),
        about: Ctx::space_epoch(&SPACE, epoch(number)),
        recipient: key_id(to),
    };
    WrappedKey {
        kind: WrapKind::SpaceKey,
        epoch: epoch(number),
        recipient: outside.recipient,
        envelope: sealed(true, &outside),
    }
}

/// Key `number`, wrapped to the next one.
pub fn link(by: u8, number: u32) -> WrappedKey {
    let outside = Outside {
        signer: device(by),
        about: Ctx::chain(&SPACE, epoch(number)),
        recipient: KeyId::from_bytes([0x77; KeyId::LEN]),
    };
    WrappedKey {
        kind: WrapKind::Older,
        epoch: epoch(number),
        recipient: outside.recipient,
        envelope: sealed(true, &outside),
    }
}

pub fn create(history: HistoryMode) -> SpaceOp {
    SpaceOp::Create {
        kind: SpaceKind::Shared,
        history,
        first_manager: member(ALICE),
        key_id: KeyId::from_bytes([1; KeyId::LEN]),
    }
}

pub fn grant(to: Grantee, role: SpaceRole) -> SpaceOp {
    SpaceOp::Grant {
        grantee: to,
        role,
        cap_bytes: None,
        payer: Payer::Owner,
    }
}

pub fn revoke(from: Grantee) -> SpaceOp {
    SpaceOp::Revoke { grantee: from }
}

pub fn rekey(number: u32, after: UpTo, team_log: ChainSeq) -> SpaceOp {
    let mut id = [0x40; KeyId::LEN];
    id[..4].copy_from_slice(&number.to_be_bytes());
    SpaceOp::Rekey {
        epoch: epoch(number),
        key_id: KeyId::from_bytes(id),
        reason: RekeyReason::Manual,
        after,
        team_log,
    }
}

/// An entry of a space's log.
pub fn point(number: u64) -> LogPoint {
    LogPoint {
        number: EntryNumber::new(number).expect("a number from 1 on"),
        hash: Hash48::from_bytes([u8::try_from(number).expect("a small number"); 48]),
    }
}

/// The team, the space, and what the group remembers of it.
pub struct Bed {
    pub team: Team,
    pub list: SpaceState,
    pub rows: BTreeMap<(super::keys::KeyPlace, super::keys::KeyFor), KeyRow>,
    pub moves: Vec<Moved>,
    pub all_from: EntryNumber,
    pub book: Book,
    pub root: RootSpace,
    pub now: u64,
}

impl Bed {
    /// Alice, Bob, Carol and Dave, the group of Bob and Carol, and no space yet.
    pub fn before() -> Bed {
        let mut team = Team::new();
        for n in [BOB, CAROL, DAVE] {
            team.joins(n, 1_000);
        }
        let sales = Op::GroupCreate {
            group: group(SALES),
            parent: None,
        };
        team.adds(ALICE, &[], sales, 1_000);
        for n in [BOB, CAROL] {
            team.puts(n, SALES, true, 1_000);
        }
        Bed {
            team,
            list: SpaceState::new(SPACE, ACCOUNT),
            rows: BTreeMap::new(),
            moves: Vec::new(),
            all_from: EntryNumber::FIRST,
            book: Book::default(),
            root: RootSpace::NotYet,
            now: 2_000,
        }
    }

    /// Alice has made the space.
    pub fn new(history: HistoryMode) -> Bed {
        let mut bed = Bed::before();
        bed.does(ALICE, create(history), &[key_for(ALICE, &person(ALICE), 1)]);
        bed
    }

    pub fn facts(&self) -> Facts<'_> {
        Facts {
            space: &self.list,
            team: &self.team.state,
            root: self.root,
            moves: HeadMoves {
                all_from: self.all_from,
                list: &self.moves,
            },
            recipients: &self.book,
            envelopes: &Outsides,
            signatures: &Sets,
        }
    }

    /// The next entry of the list, signed by the laptop of `by`.
    pub fn entry(&self, by: u8, op: SpaceOp) -> SpaceEntry {
        self.entry_in(SPACE, by, op)
    }

    pub fn entry_in(&self, space: SpaceId, by: u8, op: SpaceOp) -> SpaceEntry {
        let (seq, prev) = match self.list.chain_head() {
            Some(head) => (head.seq.next().expect("a short list"), head.hash),
            None => (ChainSeq::MIN, Hash48::ZERO),
        };
        let signer = device(by);
        let text = format!("{space}|{seq}|{prev}|{signer}|{op:?}");
        let preimage = signing_input(&SPACE_CHAIN_DOMAIN, text.as_bytes());
        SpaceEntry {
            space,
            seq,
            prev,
            hash: entry_hash(&preimage),
            epoch: RestoreEpoch::ZERO,
            signer,
            op,
            sig: sign(by, &preimage),
            cosigs: Vec::new(),
            preimage,
        }
    }

    /// The entry comes from the laptop that signed it, with its own message.
    pub fn sends(
        &self,
        by: u8,
        entry: &SpaceEntry,
        keys: &[WrappedKey],
    ) -> Result<Outcome, Refused> {
        self.sends_as(asks(by), message_of(entry.op.name()), entry, keys)
    }

    pub fn sends_as(
        &self,
        by: Asker,
        verb: Verb,
        entry: &SpaceEntry,
        keys: &[WrappedKey],
    ) -> Result<Outcome, Refused> {
        let order = Order {
            by,
            verb,
            space: SPACE,
            entry,
            keys,
        };
        take(&order, &self.facts(), at(self.now))
    }

    pub fn tries(&self, by: u8, op: SpaceOp, keys: &[WrappedKey]) -> Result<Outcome, Refused> {
        self.sends(by, &self.entry(by, op), keys)
    }

    pub fn is_refused(&self, by: u8, op: SpaceOp, keys: &[WrappedKey]) -> Refused {
        let what = format!("{op:?}");
        match self.tries(by, op, keys) {
            Err(why) => why,
            Ok(outcome) => panic!("{by} may do {what}: {outcome:?}"),
        }
    }

    /// The change is taken and its rows are stored.
    pub fn does(&mut self, by: u8, op: SpaceOp, keys: &[WrappedKey]) -> Vec<Write> {
        let entry = self.entry(by, op);
        self.stores(by, &entry, keys)
    }

    pub fn stores(&mut self, by: u8, entry: &SpaceEntry, keys: &[WrappedKey]) -> Vec<Write> {
        let taken: Taken = match self.sends(by, entry, keys) {
            Ok(Outcome::Taken(taken)) => *taken,
            Ok(Outcome::Already(added)) => panic!("{entry:?} is there already: {added:?}"),
            Err(why) => panic!("{by} cannot do {entry:?}: {why}"),
        };
        self.list = taken.state;
        for write in &taken.writes {
            match write {
                Write::Key(row) => {
                    self.rows.insert((row.place(), row.to), row.clone());
                }
                Write::DropKeys { to, through } => self.rows.retain(|_, row| {
                    row.to != super::keys::KeyFor::Somebody(*to) || row.key.epoch > *through
                }),
                Write::Entry { .. } | Write::Space(_) | Write::Grant(_) => {}
            }
        }
        self.now += 10;
        taken.writes
    }

    /// Alice lets somebody in and gives him the newest key. In a space without a look back he waits for the next one.
    pub fn lets_in(&mut self, to: Grantee, role: SpaceRole) {
        let newest = self.list.key_epoch().expect("a space").get();
        let keys = match self.list.history().expect("a space") {
            HistoryMode::Full => vec![key_for(ALICE, &to, newest)],
            HistoryMode::Forward => Vec::new(),
        };
        self.does(ALICE, grant(to, role), &keys);
    }

    /// The keys that have to come with key `number`: one for everybody who reads and is still in the team, and the key
    /// before it.
    pub fn keys_of(&self, by: u8, number: u32) -> Vec<WrappedKey> {
        let readers = self.list.active_grants().filter(|grant| grant.reads());
        let there = readers.filter(|grant| match grant.grantee {
            Grantee::Member(id) => {
                let place = self
                    .team
                    .state
                    .at_place(self.team.place())
                    .expect("the newest place");
                place.is_active(&id, at(self.now))
            }
            Grantee::Group(_) | Grantee::External { .. } | Grantee::Capability(_) => true,
        });
        let mut keys: Vec<WrappedKey> = there.map(|to| key_for(by, &to.grantee, number)).collect();
        match self.list.history() {
            Some(HistoryMode::Full) => keys.push(link(by, number - 1)),
            Some(HistoryMode::Forward) | None => {}
        }
        keys
    }

    /// Alice gives the space its next key, after this entry of its log.
    pub fn gets_a_key(&mut self, after: UpTo) {
        let number = self.list.key_epoch().expect("a space").get() + 1;
        let keys = self.keys_of(ALICE, number);
        self.does(ALICE, rekey(number, after, self.team.place()), &keys);
    }

    /// Somebody's laptop moved the head of the space to this entry.
    pub fn moves_the_head(&mut self, by: u8, number: u64) {
        let suite = azlin_regbase::new_key_suite();
        let bundle = vec![by; PublicKeys::STRONG_LEN];
        let signer = azlin_regbase::SignerPublic::new(suite, &bundle);
        self.moves.push(Moved {
            entry: point(number),
            author: Author {
                home: Home::Here,
                member: member(by),
                device: device(by),
                signer: signer.expect("the bundle has the right length").id(),
            },
        });
    }
}
