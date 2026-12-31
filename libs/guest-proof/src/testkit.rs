//! A company with real keys and a real log, and the servers that sign its heads. For the tests of this crate
//! and of the programs that use it.
//!
//! Every order goes through the functions of the product: it is written, signed, checked and applied. So a test
//! that breaks a rule of the team log stops here and not somewhere in the proof.
//!
//! A storage that somebody has broken into has more: it signs any head with [`Servers::sign`], makes a tree over
//! any rows with `TeamRows::of`, and puts any entries together with [`answer`]. What it does not have is a key
//! of a device.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use azlin_chain::{
    AskedTime, CredentialKey, Document, DocumentVerifier, GroupTime, GroupsOfMap, Running, Signed,
    SpaceHead, SpaceLog, TeamHead, TimeQuestion, TimeQuestions,
};
use azlin_merkle::LeafIndex;
use azlin_policy::{AdminQuorum, Policy};
use azlin_regbase::{
    document_verifier, CosignedBy, DocumentKey, EntryRead, Kept, MetaGroupId, Place, ReadList,
    SealPublic, SignatureSet, SignerPublic, StrongColumns,
};
use azlin_seams::{
    hash48, AccountId, AccountKind, ChainSeq, DeviceId, Domain, Entropy, EntropyError, Epoch,
    GroupId, Hash48, KeyId, MemberId, MemberKind, RestoreEpoch, SetVerifier, SpaceId, Span, Stamp,
};
use azlin_spaces::{
    apply_stored, write_entry, Actor, Authority, EntryText, HistoryMode, Judged, SpaceKind,
    SpaceOp, SpaceState, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::rows::{Row, RowId, RowWay, Shown, TeamRows};
use azlin_teamlog::{
    account_number, entry_bytes, invite_hash, names_hash, replay, settle, AccountRandom,
    CarriedOrder, DecodedEntry, EntryCodec, InviteSecret, NextMemberKeys, Op, PublicKeys, RawEntry,
    Role, Signer, TeamState, TrustedKeys, Which, Wipe, TEAM_LOG_DOMAIN,
};
use azlin_wire::values::{
    List, SealedNames, Setting, Signatures, SpaceEntryBytes, TeamEntryBytes, TeamStateRow,
    TreePlace, TreeRows,
};
use azlin_wire::verbs::{
    Cosigner, MemberProof, Neighbours, ProvenRow, SpaceEntry, TeamEntry, WhoIs,
};
use azul_crypto::kem::kem_keygen_from_seed;
use azul_crypto::registry::SUITE_STRONG_1024;

use crate::entries::read;
use crate::show::{show, NotShown};

/// The member number `n`.
pub fn member(n: u8) -> MemberId {
    MemberId::from_bytes([n; 16])
}

/// The device number `n`. The first device of member `n` has his number.
pub fn device(n: u8) -> DeviceId {
    DeviceId::from_bytes([n; 16])
}

/// The group number `n`.
pub fn group(n: u8) -> GroupId {
    GroupId::from_bytes([n; 16])
}

/// Bytes that look like random ones and are the same in each run.
struct Drawn {
    of: Vec<u8>,
    count: u64,
}

impl Drawn {
    fn new(of: &[&[u8]]) -> Drawn {
        let of = hash48("guest-proof testkit", of);
        Drawn {
            of: of.as_bytes().to_vec(),
            count: 0,
        }
    }
}

impl Entropy for Drawn {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for piece in out.chunks_mut(48) {
            self.count += 1;
            let bytes = hash48(
                "guest-proof testkit, one draw",
                &[&self.of, &self.count.to_be_bytes()],
            );
            piece.copy_from_slice(&bytes.as_bytes()[..piece.len()]);
        }
        Ok(())
    }
}

/// What stands beside an entry that names somebody. Nobody opens it in these tests.
const NAMES: &[u8] = b"sealed names";

/// The metadata group: it signs the heads. Its map names one group with one key, and that group keeps every account.
#[derive(Debug)]
pub struct Servers {
    key: DocumentKey,
    credential: CredentialKey,
    algorithms: SetVerifier,
}

impl Default for Servers {
    fn default() -> Servers {
        Servers::new(0)
    }
}

impl Servers {
    /// The group with the key number `n`.
    pub fn new(n: u8) -> Servers {
        let key = DocumentKey::generate(&mut Drawn::new(&[b"servers", &[n]]));
        let key = key.expect("a key");
        let credential = CredentialKey {
            public: key.public().clone(),
            from: Stamp::from_secs(0),
            until: Stamp::from_secs(u64::MAX),
        };
        Servers {
            key,
            credential,
            algorithms: document_verifier(),
        }
    }

    /// The public key of the group, for whoever makes a certificate of it.
    pub fn key(&self) -> &SignerPublic {
        self.key.public()
    }

    /// Signs any head, also a wrong one.
    pub fn sign<T: Document>(&self, says: T) -> Signed<T> {
        let text = says.text().expect("a short document");
        let mut drawn = Drawn::new(&[&text]);
        let set = self.key.sign(&T::DOMAIN, &text, &mut drawn);
        let set = set.expect("a signature").as_bytes().to_vec();
        Signed::new(says, self.key.public().id(), set).expect("a short document")
    }

    /// The time that the group signs, as a device has it that has just asked. Its computer was started at that moment.
    pub fn time(&self, now: Stamp) -> GroupTime {
        let question = TimeQuestion::from_bytes([7; TimeQuestion::LEN]);
        let questions = TimeQuestions::new([&question]).expect("one question");
        let group = MetaGroupId::FIRST;
        let signed = self.sign(questions.time(group, now));
        let answer = questions
            .answer(LeafIndex(0), &signed)
            .expect("the first one");
        let asked = AskedTime::new(question, Running::since_the_start(Span::ZERO));
        answer
            .check(&asked, group, None, self.documents())
            .expect("a right answer")
    }

    /// What a device with the map of these servers checks their documents with.
    pub fn documents(&self) -> DocumentVerifier<'_> {
        DocumentVerifier {
            groups: self,
            signatures: &self.algorithms,
        }
    }
}

impl GroupsOfMap for Servers {
    fn group_of(&self, _: &AccountId) -> Option<MetaGroupId> {
        Some(MetaGroupId::FIRST)
    }

    fn keys_of(&self, group: MetaGroupId) -> &[CredentialKey] {
        if group == MetaGroupId::FIRST {
            std::slice::from_ref(&self.credential)
        } else {
            &[]
        }
    }
}

/// An account with its log.
#[derive(Clone)]
pub struct Company {
    number: u8,
    account: AccountId,
    state: TeamState,
    log: Vec<(TeamEntry, RawEntry)>,
    now: Stamp,
    keys: Rc<RefCell<BTreeMap<DeviceId, Rc<DocumentKey>>>>,
}

impl Company {
    /// The company number `n`, opened by member 1 with device 1.
    pub fn new(n: u8) -> Company {
        let random = AccountRandom::from_bytes([n; 16]);
        let first = Rc::new(device_key(n, &device(1)));
        let account = account_number(first.public(), &random);
        let mut company = Company {
            number: n,
            account,
            state: TeamState::empty(account),
            log: Vec::new(),
            now: Stamp::from_secs(1_000_000),
            keys: Rc::new(RefCell::new([(device(1), first)].into())),
        };
        let genesis = Op::Genesis {
            owner: member(1),
            device: device(1),
            member_keys: company.member_keys(1, Epoch::FIRST),
            device_keys: company.keys_of(&device(1)),
            random,
            policy: Policy::defaults(AccountKind::Team),
            names_key: KeyId::from_bytes([0x4E; KeyId::LEN]),
        };
        company.adds(1, &[], genesis);
        company
    }

    /// The number of the account.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The hash of the first entry, as an invitation names it.
    pub fn first_entry(&self) -> Hash48 {
        self.log[0].1.hash
    }

    /// The state after the newest entry.
    pub fn state(&self) -> &TeamState {
        &self.state
    }

    /// The time of the leader.
    pub fn now(&self) -> Stamp {
        self.now
    }

    /// Lets time go by.
    pub fn waits(&mut self, seconds: u64) {
        self.now = Stamp::from_secs(self.now.as_secs() + seconds);
    }

    /// The entries as the storage sends them, the first one first.
    pub fn entries(&self) -> impl Iterator<Item = &TeamEntry> {
        self.log.iter().map(|(sent, _)| sent)
    }

    /// The entries as they were read, the first one first. Each has the time at which the leader took it, and its hash.
    pub fn log(&self) -> impl Iterator<Item = (&TeamEntry, &RawEntry)> {
        self.log.iter().map(|(sent, entry)| (sent, entry))
    }

    /// The place of the newest entry.
    pub fn place(&self) -> Place {
        let newest = &self.log.last().expect("a first entry").1;
        Place {
            seq: newest.seq,
            hash: newest.hash,
            restores: self.state.tip().epoch(),
        }
    }

    /// The key of a device.
    pub fn key(&self, device: &DeviceId) -> Rc<DocumentKey> {
        let mut keys = self.keys.borrow_mut();
        let key = keys.entry(*device);
        Rc::clone(key.or_insert_with(|| Rc::new(device_key(self.number, device))))
    }

    /// The public key with which a device signs.
    pub fn signer(&self, device: &DeviceId) -> SignerPublic {
        self.key(device).public().clone()
    }

    fn keys_of(&self, device: &DeviceId) -> PublicKeys {
        let of = [b"device".as_slice(), &[self.number], device.as_bytes()];
        with_a_seal_key(&self.signer(device), &of)
    }

    /// The keys of member `n` with this number. The ones with which he joins have the first number.
    pub fn member_keys(&self, n: u8, number: Epoch) -> PublicKeys {
        let number = number.get().to_be_bytes();
        let of = [b"member".as_slice(), &[self.number], &[n], &number];
        let signer = DocumentKey::generate(&mut Drawn::new(&of)).expect("a key");
        with_a_seal_key(signer.public(), &of)
    }

    /// The order with which a device of member `n` gives him his next keys.
    pub fn member_rekey(&self, n: u8) -> Op {
        let epoch = self.state.next_member_key_number(&member(n));
        let epoch = epoch.expect("a member with a key");
        Op::MemberRekey {
            member: member(n),
            keys: NextMemberKeys {
                epoch,
                keys: self.member_keys(n, epoch),
            },
        }
    }

    /// The next entry of the log, signed by device `by` and confirmed by the devices `along`.
    pub fn adds(&mut self, by: u8, along: &[u8], op: Op) {
        self.adds_signed(Signer::Device(device(by)), by, along, op);
    }

    /// The next entry of the log, signed by anybody whose key has the number `key`. Example: the code on a paper.
    pub fn adds_signed(&mut self, signer: Signer, key: u8, along: &[u8], op: Op) {
        self.waits(10);
        let entry = self.next(signer, op);
        let along: Vec<DeviceId> = along.iter().map(|n| device(*n)).collect();
        self.takes(self.signed(&entry, &device(key), &along));
    }

    /// An order as member `by` signs it now with his first device. It is not in the log, and others can still sign it.
    pub fn order(&self, by: u8, op: Op) -> DecodedEntry {
        self.next(Signer::Device(device(by)), op)
    }

    /// Device `by` puts an order into an entry of its own, because others have written into the log since it was signed.
    /// Beside it stand the signatures of whoever gave the order and of the devices `along`.
    pub fn carries(&mut self, by: u8, order: &DecodedEntry, along: &[u8]) {
        self.waits(10);
        self.takes(self.carried(by, order, along));
    }

    /// That entry. Whether it is allowed is the question of whoever takes it.
    ///
    /// # Panics
    ///
    /// Not a device gave the order, or it is one that nobody can carry.
    pub fn carried(&self, by: u8, order: &DecodedEntry, along: &[u8]) -> TeamEntry {
        let Signer::Device(giver) = order.signer else {
            panic!("here only devices give orders that are carried");
        };
        let along = along.iter().map(|n| device(*n));
        let signers: Vec<DeviceId> = std::iter::once(giver).chain(along).collect();
        let given = self.signed(order, &giver, &signers);
        let carried = CarriedOrder::read(given.entry.as_bytes());
        let op = Op::OrderCarry {
            order: carried.expect("an order that can be carried"),
        };
        let entry = self.next(Signer::Device(device(by)), op);
        TeamEntry {
            cosigners: given.cosigners,
            ..self.signed(&entry, &device(by), &[])
        }
    }

    fn next(&self, signer: Signer, op: Op) -> DecodedEntry {
        let next = self.log.last().map(|(_, newest)| newest);
        let seq = next.map_or(ChainSeq::MIN, |newest| newest.seq.next().expect("short"));
        DecodedEntry {
            account: self.account,
            seq,
            prev: next.map_or(Hash48::ZERO, |newest| newest.hash),
            at: self.now,
            epoch: self.state.tip().epoch(),
            signer,
            names: op.names_about().map(|_| names_hash(NAMES)),
            op,
        }
    }

    /// Any entry, signed with the keys of these devices. Whether it is allowed is the question of whoever takes
    /// it. The sealed names go beside it when it signs their hash.
    pub fn signed(&self, entry: &DecodedEntry, by: &DeviceId, along: &[DeviceId]) -> TeamEntry {
        let bytes = entry_bytes(entry).expect("a short entry");
        // `entry_bytes` has the domain in front, and `sign` puts it there itself.
        let text = &bytes[TEAM_LOG_DOMAIN.as_str().len() + 1..];
        let sign = |device: &DeviceId| {
            let mut drawn = Drawn::new(&[device.as_bytes(), &bytes]);
            let set = self.key(device).sign(&TEAM_LOG_DOMAIN, text, &mut drawn);
            set.expect("a signature")
        };
        let cosigners = along.iter().map(|device| Cosigner {
            by: CosignedBy::Device { device: *device },
            signatures: sign(device),
        });
        TeamEntry {
            signatures: Signatures::new(sign(by).as_bytes().to_vec()).expect("a set"),
            cosigners: List::new(cosigners.collect()).expect("few"),
            passkeys: List::new(Vec::new()).expect("none"),
            names: match entry.names {
                Some(_) => Setting::Is(SealedNames::new(NAMES.to_vec()).expect("short")),
                None => Setting::Unset,
            },
            entry: TeamEntryBytes::new(bytes.clone()).expect("a short entry"),
        }
    }

    /// The signature of a device under any text. Example: under an entry of a member list.
    pub fn signs(&self, device: &DeviceId, domain: &Domain, text: &[u8]) -> Signatures {
        let mut drawn = Drawn::new(&[device.as_bytes(), text]);
        let set = self.key(device).sign(domain, text, &mut drawn);
        let set = set.expect("a signature").as_bytes().to_vec();
        Signatures::new(set).expect("a set")
    }

    /// What a device has that has read the log up to now, and that reads nothing more.
    pub fn read_so_far(&self) -> ReadSoFar<TeamState> {
        ReadSoFar {
            state: self.settled(),
            hashes: self.log.iter().map(|(_, entry)| entry.hash).collect(),
        }
    }

    /// The entry at a place, as the storage reads it.
    pub fn entry_at(&self, place: ChainSeq) -> Result<TeamEntry, NoSuchEntry> {
        let found = self.log.get(place.get() as usize);
        found.map(|(sent, _)| sent.clone()).ok_or(NoSuchEntry)
    }

    /// Checks an entry as a member does, and applies it.
    fn takes(&mut self, sent: TeamEntry) {
        let entry = read(&sent).expect("an entry");
        self.state = replay(
            self.state.clone(),
            std::slice::from_ref(&entry),
            &document_verifier(),
            &TrustedKeys::none(),
            &EntryCodec,
            &[self.now],
            self.now,
        )
        .expect("the entry is right");
        self.log.push((sent, entry));
    }

    /// Member `by` invites member `n`, who joins with device `n`.
    pub fn lets_in(&mut self, by: u8, n: u8, role: Role, groups: &[u8]) {
        let groups = groups.iter().map(|n| group(*n)).collect();
        self.adds(by, &[], invitation(n, role, groups));
        self.adds(n, &[by], self.join(n, n));
    }

    /// The order with which member `n` joins with the device number `with`.
    pub fn join(&self, n: u8, with: u8) -> Op {
        Op::MemberJoin {
            member: member(n),
            device: device(with),
            member_keys: self.member_keys(n, Epoch::FIRST),
            device_keys: self.keys_of(&device(with)),
            secret: InviteSecret([n; 32]),
        }
    }

    /// The order that gives member `n` the device number `with`.
    pub fn device_add(&self, n: u8, with: u8) -> Op {
        Op::DeviceAdd {
            member: member(n),
            device: device(with),
            keys: self.keys_of(&device(with)),
            note: None,
        }
    }

    /// Member `n` lets in the device number `with` himself, and its hold goes by.
    pub fn gets_a_device(&mut self, n: u8, with: u8) {
        self.adds(n, &[], self.device_add(n, with));
        self.waits(A_WEEK);
    }

    /// The owner gives this member a role, and the time goes by until he may do everything in it: the day that such an order
    /// can take, and the first seven days.
    pub fn gets_role(&mut self, n: u8, role: Role) {
        let op = Op::MemberRole {
            member: member(n),
            role,
            admin_scope: None,
        };
        self.adds(1, &[], op);
        self.waits(A_WEEK + 24 * 3600);
    }

    /// The owner makes the rule that so many owners and administrators have to sign what is important, and any wait of it
    /// goes by.
    pub fn asks_for(&mut self, admins: u8) {
        let quorum = AdminQuorum::new(admins).expect("a number that is allowed");
        self.adds(1, &[], Op::AdminQuorumSet { quorum });
        self.waits(A_WEEK);
    }

    /// The owner takes this member out, and the time goes by in which somebody could stop it.
    pub fn takes_out(&mut self, n: u8) {
        self.adds(1, &[], Op::MemberRemove { member: member(n) });
        self.waits(A_WEEK);
    }

    /// Member `n` takes the device number `out` of his away.
    pub fn takes_out_device(&mut self, n: u8, out: u8) {
        let op = Op::DeviceRemove {
            which: Which::One {
                device: device(out),
            },
            wipe: Wipe::Keep,
        };
        self.adds(n, &[], op);
    }

    /// The owner makes the group number `n`, below another one.
    pub fn makes_group(&mut self, n: u8, parent: Option<u8>) {
        let op = Op::GroupCreate {
            group: group(n),
            parent: parent.map(group),
        };
        self.adds(1, &[], op);
    }

    /// The owner puts member `n` into a group, or takes him out of it.
    pub fn puts(&mut self, n: u8, into: u8, present: bool) {
        let op = Op::GroupMember {
            group: group(into),
            member: member(n),
            present,
        };
        self.adds(1, &[], op);
    }

    /// The state at the time of now.
    pub fn settled(&self) -> TeamState {
        let mut then = self.state.clone();
        let _what_counts_now = settle(&mut then, self.now);
        then
    }

    /// Every row of now, for a storage that wants to change one.
    pub fn each_row(&self) -> Vec<Row> {
        self.settled().each_row().collect()
    }

    /// The head of the log with this root.
    pub fn head_with(&self, state: Hash48) -> TeamHead {
        TeamHead {
            account: self.account,
            place: self.place(),
            state,
            times: self.state.tip().times().expect("a first entry"),
            signed: self.now,
        }
    }

    /// The head that honest servers sign now.
    pub fn head(&self, servers: &Servers) -> Signed<TeamHead> {
        let rows = self.settled().rows().expect("a tree");
        servers.sign(self.head_with(rows.root()))
    }

    /// The answer of an honest storage.
    pub fn answers(&self, servers: &Servers, who: &WhoIs) -> (Signed<TeamHead>, MemberProof) {
        let proof = self.shows(who).expect("an answer");
        (self.head(servers), proof)
    }

    /// The body of that answer, or why there is none.
    pub fn shows(&self, who: &WhoIs) -> Result<MemberProof, NotShown<NoSuchEntry>> {
        let team = self.settled();
        let rows = team.rows().expect("a tree");
        let mut entry = |place: ChainSeq| {
            let found = self.log.get(place.get() as usize);
            found.map(|(sent, _)| sent.clone()).ok_or(NoSuchEntry)
        };
        show(&team, &rows, who, self.now, &mut entry)
    }
}

/// A list as a device has read it, and the hashes of its entries.
#[derive(Clone, Debug)]
pub struct ReadSoFar<T> {
    /// The list after the last entry that was read.
    pub state: T,
    hashes: Vec<Hash48>,
}

impl<T> ReadList for ReadSoFar<T> {
    fn restores(&self) -> RestoreEpoch {
        RestoreEpoch::new(0)
    }

    fn entry(&self, seq: ChainSeq) -> EntryRead {
        match self.hashes.get(seq.get() as usize) {
            Some(hash) => EntryRead::Hash(*hash),
            None => EntryRead::NotReadYet,
        }
    }

    fn kept_since(&self, _: RestoreEpoch) -> Kept {
        Kept::NotKnown
    }
}

/// A space of a company with its member list, and the real signatures of the devices under it.
///
/// Whether somebody may give an order is not checked here, because that is the question of `azlin_spaces`: the test says by
/// which rule it was let in.
#[derive(Clone, Debug)]
pub struct Space {
    read: ReadSoFar<SpaceState>,
    log: Vec<SpaceEntry>,
}

impl Space {
    /// Member `by` makes the space number `n` with his first device, and manages it.
    pub fn new(company: &Company, by: u8, n: u8) -> Space {
        let mut space = Space {
            read: ReadSoFar {
                state: SpaceState::new(SpaceId::from_bytes([n; 16]), company.account()),
                hashes: Vec::new(),
            },
            log: Vec::new(),
        };
        let create = SpaceOp::Create {
            kind: SpaceKind::Shared,
            history: HistoryMode::Full,
            first_manager: member(by),
            key_id: KeyId::from_bytes([n; 32]),
        };
        space.adds(company, by, Authority::Creator, create);
        space
    }

    /// The number of the space.
    pub fn id(&self) -> SpaceId {
        self.read.state.id()
    }

    /// The state after the newest entry.
    pub fn state(&self) -> &SpaceState {
        &self.read.state
    }

    /// What a device has that has read the list up to now, and that reads nothing more.
    pub fn read_so_far(&self) -> ReadSoFar<SpaceState> {
        self.read.clone()
    }

    /// The entry at a place, as the storage reads it.
    pub fn entry_at(&self, place: ChainSeq) -> Result<SpaceEntry, NoSuchEntry> {
        let found = self.log.get(place.get() as usize);
        found.cloned().ok_or(NoSuchEntry)
    }

    /// An order that would come next, signed by the first device of member `by`. It is not in the list.
    pub fn next(&self, company: &Company, by: u8, op: SpaceOp) -> SpaceEntry {
        self.signed(company, by, op).1
    }

    fn signed(
        &self,
        company: &Company,
        by: u8,
        op: SpaceOp,
    ) -> (azlin_spaces::SpaceEntry, SpaceEntry) {
        let text = EntryText {
            space: self.id(),
            seq: ChainSeq::new(self.log.len() as u64),
            prev: self.read.hashes.last().copied().unwrap_or(Hash48::ZERO),
            epoch: RestoreEpoch::new(0),
            signer: device(by),
            team: company.place(),
            op,
        };
        let written = write_entry(&text).expect("a short entry");
        let signatures = company.signs(&device(by), &SPACE_CHAIN_DOMAIN, &written);
        let bytes = text.preimage().expect("a short entry");
        let sent = SpaceEntry {
            entry: SpaceEntryBytes::new(bytes).expect("a short entry"),
            signatures: signatures.clone(),
            cosigners: List::new(Vec::new()).expect("none"),
            passkeys: List::new(Vec::new()).expect("none"),
        };
        let set = signatures.as_bytes().to_vec();
        let entry = text.signed(set, Vec::new(), Vec::new());
        (entry.expect("a short entry"), sent)
    }

    /// The next entry, signed by the first device of member `by`, whom this rule allows it.
    pub fn adds(&mut self, company: &Company, by: u8, authority: Authority, op: SpaceOp) {
        let (entry, sent) = self.signed(company, by, op);
        let judged = Judged {
            by: Actor {
                account: company.account(),
                member: member(by),
            },
            authority,
            counts_from: company.now(),
            wait: None,
        };
        let state = &mut self.read.state;
        apply_stored(state, &entry, &judged, company.now()).expect("the test has checked it");
        self.read.hashes.push(entry.hash);
        self.log.push(sent);
    }

    /// The head that honest servers sign now.
    pub fn head(&self, company: &Company, servers: &Servers) -> Signed<SpaceHead> {
        let newest = self.state().chain_head().expect("a first entry");
        let times = self.state().chain().tip().times();
        servers.sign(SpaceHead {
            account: company.account(),
            space: self.id(),
            place: Place {
                seq: newest.seq,
                hash: newest.hash,
                restores: RestoreEpoch::new(0),
            },
            times: times.expect("a first entry"),
            log: SpaceLog::Never {
                restores: RestoreEpoch::new(0),
            },
            signed: company.now(),
        })
    }
}

/// A key to which somebody seals files, the one with the number `n`.
pub fn seal_key(n: u8) -> SealPublic {
    let (public, _) = kem_keygen_from_seed(SUITE_STRONG_1024, &[n; 32]).expect("a key");
    SealPublic::new(public.suite, public.bytes).expect("the length of the suite")
}

/// The log of the test has no entry at that place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoSuchEntry;

/// Longer than any wait of an order in these tests.
pub const A_WEEK: u64 = 7 * 24 * 3600;

/// The order that invites member `n`, who has the secret with his number.
pub fn invitation(n: u8, role: Role, groups: BTreeSet<GroupId>) -> Op {
    Op::MemberInvite {
        member: member(n),
        kind: MemberKind::Person,
        role,
        invite_hash: invite_hash(&InviteSecret([n; 32])),
        groups,
        app: None,
    }
}

/// These keys that sign, with one to which others seal. Everybody has another one.
fn with_a_seal_key(signer: &SignerPublic, of: &[&[u8]]) -> PublicKeys {
    let mut seed = [0; 32];
    let drawn = Drawn::new(&[b"sealing", &of.concat()]).fill(&mut seed);
    drawn.expect("bytes");
    let (sealing, _) = kem_keygen_from_seed(SUITE_STRONG_1024, &seed).expect("a key");
    let columns = StrongColumns::new(signer.suite(), sealing.bytes, signer.keys().to_vec());
    PublicKeys::from_columns(columns.expect("the lengths of the suite")).expect("a key")
}

fn device_key(company: u8, device: &DeviceId) -> DocumentKey {
    let mut drawn = Drawn::new(&[b"device", &[company], device.as_bytes()]);
    DocumentKey::generate(&mut drawn).expect("a key")
}

/// An answer that somebody puts together: these entries, and these rows out of this tree.
///
/// # Panics
///
/// One of the rows is not in the tree.
pub fn answer(entries: Vec<TeamEntry>, tree: &TeamRows, ids: &[RowId]) -> MemberProof {
    let mut rows: Vec<ProvenRow> = ids.iter().map(|id| way(tree, id)).collect();
    rows.sort_by_key(|row| row.place);
    MemberProof {
        entries: List::new(entries).expect("few entries"),
        size: TreeRows::new(tree.size()).expect("a tree"),
        rows: List::new(rows).expect("few rows"),
        neighbours: Setting::Unset,
    }
}

/// The way of one row.
///
/// # Panics
///
/// The row is not in the tree.
pub fn way(tree: &TeamRows, id: &RowId) -> ProvenRow {
    match tree.show(id).expect("a tree") {
        Shown::There(way) => proven(way),
        Shown::NotThere { .. } => panic!("there is no row {id:?}"),
    }
}

/// The neighbours of a row that is not there.
///
/// # Panics
///
/// The row is there.
pub fn neighbours(tree: &TeamRows, id: &RowId) -> Neighbours {
    let setting = |way: Option<RowWay>| match way {
        Some(way) => Setting::Is(proven(way)),
        None => Setting::Unset,
    };
    match tree.show(id).expect("a tree") {
        Shown::There(_) => panic!("there is a row {id:?}"),
        Shown::NotThere { before, after } => Neighbours {
            before: setting(before),
            after: setting(after),
        },
    }
}

fn proven(way: RowWay) -> ProvenRow {
    ProvenRow {
        row: TeamStateRow::new(way.row).expect("a short row"),
        place: TreePlace::new(way.place).expect("a place"),
        path: List::new(way.path).expect("a short way"),
    }
}

/// The restore number `n`.
pub fn restores(n: u64) -> RestoreEpoch {
    RestoreEpoch::new(n)
}
