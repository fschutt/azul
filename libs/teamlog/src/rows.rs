//! The team as a hash tree, so that one row can be shown to somebody who may not read the log
//! (planning/architecture.md section 5.9 "The team log and the space chains" and section 5.12 "Guests").
//!
//! Example: a company shares a folder with Carol, who has an account of her own. Before Carol's computer
//! takes a file of Anna's, it has to know that Anna still works there. The node shows her Anna's row and
//! the hashes on the way to the root, and the root stands in the signed head of the log
//! (`azlin_chain::TeamHead::state`). Every member and every node computes the root of the same place out of
//! the entries, so a node cannot show Carol another team than it shows the members.
//!
//! ## The rows
//!
//! One for each member, each device, each group and each direct membership of a group, with the open facts
//! only: no name, and of the keys only their ids. One more row holds the hash of the whole
//! state ([`TeamState::state_hash`]), so that the root is bound to everything else as well.
//!
//! The rows are sorted by a hash of their kind and their ids ([`RowId::name`]). Where somebody is not in
//! the team, the answer shows the two rows between which he would stand. Those two travel closed, as two
//! hashes each, so whoever asks for a stranger does not learn the numbers of two other members.
//!
//! A row names some entries by their number without a hash: the one since when somebody has his role, for example.
//! That is enough here. The head that has the root also has the hash of the newest entry, so it belongs to one
//! log, and in one log a number is one entry.
//!
//! ## What a way to the root says
//!
//! The number of rows is not signed. It gives the sides of the way, left or right at each step, and some
//! wrong numbers lead to the same root for one row. That is no harm: both neighbours are checked under ONE
//! number, and two rows whose ways have the sides of neighbours stand beside each other in the tree that was
//! signed. The same holds for the first row and the last one. So this number is compared with nothing, shown
//! to nobody and kept nowhere.

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_merkle::{
    verify_inclusion, Hash, InclusionProof, LeafIndex, MemStore, ProofError, Tree, TreeAlg,
    TreeError, TreeSize,
};
use azlin_regbase::written::{case, case_of, fields, group, parts};
use azlin_regbase::{NotRead, OwnNumber, SignerId};
use azlin_seams::{
    hash48, ChainSeq, DeviceId, GroupId, Hash48, KeyId, MemberId, MemberKind, Stamp,
};

use crate::codec::Part;
use crate::devices::{Device, DeviceState, PublicKeys};
use crate::effective::{counts_for_everyone, goes_up};
use crate::groups::{Group, GroupFacts, MemberFacts};
use crate::members::{Away, KeyStands, LogMoment, Member, MemberState, MOST_AWAY};
use crate::ops::{GroupKind, GroupRole, GroupState};
use crate::roles::Role;
use crate::state::{TeamState, MAX_GROUP_DEPTH};

/// The domain of the name of a row.
///
/// Implements planning/architecture.md section 2.5 (each structure has its own domain string).
///
/// Caller: `RowId::name`.
pub const ROW_NAME_DOMAIN: &str = "azlin-teamlog-row-name-v1";

/// The domain of the hash of what a row says.
///
/// Implements planning/architecture.md section 2.5 (each structure has its own domain string).
///
/// Caller: `leaf`.
pub const ROW_DOMAIN: &str = "azlin-teamlog-row-v1";

/// The most bytes of a row. Most have about 150. The longest one is that of a member who was suspended and came back 16
/// times ([`MOST_AWAY`]), with about 950.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `read_row`; `libs/wire` allows more.
pub const ROW_MOST: u32 = 1024;

const ROW: Limits = Limits {
    max_input: ROW_MOST,
    max_depth: 6,
    max_items: 16,
    max_total_items: 256,
    max_text: 48,
};

/// Which row it is.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `TeamRows::show`, `is_none`; azlin-guest-proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RowId {
    /// The hash of the whole state.
    State,
    /// A member.
    Member(MemberId),
    /// A device.
    Device(DeviceId),
    /// A group.
    Group(GroupId),
    /// A member in a group itself, and not through another group.
    InGroup {
        /// The group.
        group: GroupId,
        /// The member.
        member: MemberId,
    },
}

impl RowId {
    /// The name by which the rows are sorted: a hash of the kind and the ids.
    pub fn name(&self) -> Hash48 {
        match self {
            RowId::State => hash48(ROW_NAME_DOMAIN, &[&[1]]),
            RowId::Member(id) => hash48(ROW_NAME_DOMAIN, &[&[2], id.as_bytes()]),
            RowId::Device(id) => hash48(ROW_NAME_DOMAIN, &[&[3], id.as_bytes()]),
            RowId::Group(id) => hash48(ROW_NAME_DOMAIN, &[&[4], id.as_bytes()]),
            RowId::InGroup { group, member } => hash48(
                ROW_NAME_DOMAIN,
                &[&[5], group.as_bytes(), member.as_bytes()],
            ),
        }
    }
}

/// A member, as his row says it.
///
/// Implements planning/architecture.md section 5.3 (`reg_member`).
///
/// Caller: `Row::Member`; azlin-guest-proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    /// His number.
    pub id: MemberId,
    /// A person or an app.
    pub kind: MemberKind,
    /// His role in the account.
    pub role: Role,
    /// The first place of the log at which he has this role. The order that gave it can stand before it, because
    /// some orders wait.
    pub role_from: ChainSeq,
    /// Whether he has joined, is locked or was taken out.
    pub state: MemberState,
    /// From this time on an app may do no more.
    pub ends: Option<Stamp>,
    /// The first place of the log at which he is not active any more: he was locked or taken out.
    pub out_from: Option<ChainSeq>,
    /// The time from which that counts. It is there exactly when the place is.
    pub out_at: Option<Stamp>,
    /// The times in which he was locked and which are over, oldest first, at most [`MOST_AWAY`]. What his devices signed
    /// in one of them counts for nobody ([`Away::covers`]).
    pub away: Vec<Away>,
    /// His newest key. Whoever has not joined has none.
    pub key: Option<MemberKeyRow>,
}

/// The newest key to which something is sealed for a member, as his row says it.
///
/// The public key itself stands only in the entry, which a device of his has signed. The metadata group signs the row, so
/// with the id alone whoever has the servers could name a key of his own, and would open what somebody seals to Carol.
///
/// Implements planning/architecture.md section 5.5 and section 5.12.
///
/// Caller: `MemberRow`; azlin-guest-proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberKeyRow {
    /// The entry that brought it: `genesis`, `member_join` or `member_rekey`.
    pub from: ChainSeq,
    /// Its id ([`seal_id`]).
    pub id: KeyId,
    /// Whether something may be sealed to it.
    pub state: KeyIs,
}

/// Whether something may be sealed to the newest key of a member.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `MemberKeyRow`; azlin-guest-proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyIs {
    /// Yes.
    Good,
    /// No: a device that had it was taken out, or he has other ways back in now. A device of his makes the next one.
    Due,
}

/// The id of the key to which somebody seals for whoever has these keys.
///
/// Implements planning/architecture.md section 5.5.
///
/// Caller: `TeamState::member_row`; azlin-guest-proof, which compares it with the row.
pub fn seal_id(keys: &PublicKeys) -> KeyId {
    let columns = keys.columns();
    KeyId::of_sealing(columns.suite(), columns.kem_pub())
}

/// A device, as its row says it.
///
/// Implements planning/architecture.md section 5.3 (`reg_device`).
///
/// Caller: `Row::Device`; azlin-guest-proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceRow {
    /// Its number.
    pub id: DeviceId,
    /// Whose device it is. That never changes.
    pub member: MemberId,
    /// The name of the key that checks its signatures. That never changes either.
    pub key: SignerId,
    /// In its hold, active or taken out.
    pub state: DeviceState,
    /// When its hold ends or ended; `None` for a device that had none. It stays when the device is taken
    /// out, because what a device signed in its hold never counts when it was taken out before the end.
    pub hold: Option<Stamp>,
    /// When it was taken out.
    pub taken_out: Option<Stamp>,
    /// The first place of the log at which it is out.
    pub out_from: Option<ChainSeq>,
}

/// A group, as its row says it.
///
/// Implements planning/architecture.md section 5.3 (`reg_group`).
///
/// Caller: `Row::Group`; azlin-guest-proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupRow {
    /// Its number.
    pub id: GroupId,
    /// The group above it.
    pub parent: Option<GroupId>,
    /// What it is for.
    pub kind: GroupKind,
    /// The end day of a project.
    pub ends: Option<Stamp>,
    /// The place of the newest entry that changed it.
    pub changed: ChainSeq,
}

/// A direct membership, as its row says it.
///
/// Implements planning/architecture.md section 5.3 (`reg_group_member`).
///
/// Caller: `Row::InGroup`; azlin-guest-proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InGroupRow {
    /// The group.
    pub group: GroupId,
    /// The member.
    pub member: MemberId,
    /// His role there.
    pub role: GroupRole,
    /// His own end there. A project can be over before that.
    pub ends: Option<Stamp>,
}

/// One row of the tree.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `open`; azlin-guest-proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// The hash of the whole state.
    State(Hash48),
    /// A member.
    Member(MemberRow),
    /// A device.
    Device(DeviceRow),
    /// A group.
    Group(GroupRow),
    /// A member in a group itself.
    InGroup(InGroupRow),
}

impl Row {
    /// Which row it is.
    pub fn id(&self) -> RowId {
        match self {
            Row::State(_) => RowId::State,
            Row::Member(row) => RowId::Member(row.id),
            Row::Device(row) => RowId::Device(row.id),
            Row::Group(row) => RowId::Group(row.id),
            Row::InGroup(row) => RowId::InGroup {
                group: row.group,
                member: row.member,
            },
        }
    }

    fn put(&self) -> Value {
        match self {
            Row::State(hash) => case(1, [hash.put()]),
            Row::Member(row) => {
                let MemberRow {
                    id,
                    kind,
                    role,
                    role_from,
                    state,
                    ends,
                    out_from,
                    out_at,
                    away,
                    key,
                } = row;
                let row = group([
                    id.put(),
                    kind.put(),
                    role.put(),
                    OwnNumber(*role_from).put(),
                    state.put(),
                    ends.put(),
                    out_from.map(OwnNumber).put(),
                    out_at.put(),
                    Value::Array(away.iter().map(put_away).collect()),
                    key.put(),
                ]);
                case(2, [row])
            }
            Row::Device(row) => {
                let DeviceRow {
                    id,
                    member,
                    key,
                    state,
                    hold,
                    taken_out,
                    out_from,
                } = row;
                let row = group([
                    id.put(),
                    member.put(),
                    key.put(),
                    state.put(),
                    hold.put(),
                    taken_out.put(),
                    out_from.map(OwnNumber).put(),
                ]);
                case(3, [row])
            }
            Row::Group(row) => {
                let GroupRow {
                    id,
                    parent,
                    kind,
                    ends,
                    changed,
                } = row;
                let row = group([
                    id.put(),
                    parent.put(),
                    kind.put(),
                    ends.put(),
                    OwnNumber(*changed).put(),
                ]);
                case(4, [row])
            }
            Row::InGroup(row) => {
                let InGroupRow {
                    group: of,
                    member,
                    role,
                    ends,
                } = row;
                case(5, [group([of.put(), member.put(), role.put(), ends.put()])])
            }
        }
    }

    fn bytes(&self) -> Result<Vec<u8>, NoRow> {
        encode(&self.put(), &ROW).map_err(|_| NoRow::Bytes(NotRead::OverLimit))
    }
}

fn put_away(Away { from, to }: &Away) -> Value {
    group([
        OwnNumber(from.place).put(),
        from.at.put(),
        OwnNumber(to.place).put(),
        to.at.put(),
    ])
}

/// The times in which a member was locked. Each one ends after it began, and the next one begins after that.
fn take_away(value: &Value) -> Result<Vec<Away>, NotRead> {
    let list = value.as_array().ok_or(NotRead::OtherKind)?;
    if list.len() > MOST_AWAY {
        return Err(NotRead::OverLimit);
    }
    let is_before = |a: LogMoment, b: LogMoment| a.place <= b.place && a.at <= b.at;
    let mut all: Vec<Away> = Vec::with_capacity(list.len());
    for one in list {
        let [from, from_at, to, to_at] = fields(one)?;
        let from = LogMoment {
            place: OwnNumber::take(from)?.0,
            at: Part::take(from_at)?,
        };
        let to = LogMoment {
            place: OwnNumber::take(to)?.0,
            at: Part::take(to_at)?,
        };
        let is_next = all.last().is_none_or(|last| is_before(last.to, from));
        if !is_next || !is_before(from, to) {
            return Err(NotRead::NotAllowed);
        }
        all.push(Away { from, to });
    }
    Ok(all)
}

impl Part for MemberKeyRow {
    fn put(&self) -> Value {
        let MemberKeyRow { from, id, state } = self;
        group([OwnNumber(*from).put(), id.put(), state.put()])
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        let [from, id, state] = fields(value)?;
        Ok(MemberKeyRow {
            from: OwnNumber::take(from)?.0,
            id: Part::take(id)?,
            state: Part::take(state)?,
        })
    }
}

impl Part for KeyIs {
    fn put(&self) -> Value {
        Value::Uint(match self {
            KeyIs::Good => 1,
            KeyIs::Due => 2,
        })
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        match value.as_uint().ok_or(NotRead::OtherKind)? {
            1 => Ok(KeyIs::Good),
            2 => Ok(KeyIs::Due),
            _ => Err(NotRead::UnknownCase),
        }
    }
}

/// Words of a state that no entry has, so they have no number in the codec of the entries.
impl Part for MemberState {
    fn put(&self) -> Value {
        Value::Uint(match self {
            MemberState::Invited => 1,
            MemberState::Pending => 2,
            MemberState::Active => 3,
            MemberState::Suspended => 4,
            MemberState::Removed => 5,
        })
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        match value.as_uint().ok_or(NotRead::OtherKind)? {
            1 => Ok(MemberState::Invited),
            2 => Ok(MemberState::Pending),
            3 => Ok(MemberState::Active),
            4 => Ok(MemberState::Suspended),
            5 => Ok(MemberState::Removed),
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Part for DeviceState {
    fn put(&self) -> Value {
        match self {
            DeviceState::Pending { hold_until } => case(1, [hold_until.put()]),
            DeviceState::Active => case(2, []),
            DeviceState::Revoked => case(3, []),
        }
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [hold_until] = parts(rest)?;
                Ok(DeviceState::Pending {
                    hold_until: Part::take(hold_until)?,
                })
            }
            (2, rest) => parts::<0>(rest).map(|_| DeviceState::Active),
            (3, rest) => parts::<0>(rest).map(|_| DeviceState::Revoked),
            _ => Err(NotRead::UnknownCase),
        }
    }
}

/// A row as it travels.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Travels {
    /// With everything that it says.
    Open(Row),
    /// Only its name, and the hash of what it says.
    Closed { name: Hash48, says: Hash48 },
}

impl Travels {
    fn bytes(&self) -> Result<Vec<u8>, NoRow> {
        match self {
            Travels::Open(row) => row.bytes(),
            Travels::Closed { name, says } => encode(&case(6, [name.put(), says.put()]), &ROW)
                .map_err(|_| NoRow::Bytes(NotRead::OverLimit)),
        }
    }

    fn name(&self) -> Hash48 {
        match self {
            Travels::Open(row) => row.id().name(),
            Travels::Closed { name, .. } => *name,
        }
    }

    fn says(&self) -> Result<Hash48, NoRow> {
        match self {
            Travels::Open(row) => Ok(says(&row.bytes()?)),
            Travels::Closed { says, .. } => Ok(*says),
        }
    }
}

/// Reads a row as it travelled. It proves as much as its way to a signed root.
fn read_row(bytes: &[u8]) -> Result<Travels, NoRow> {
    let value = decode(bytes, &ROW).map_err(|_| NoRow::Bytes(NotRead::OtherKind))?;
    let read = take(&value).map_err(NoRow::Bytes)?;
    // One form, as everywhere: a row that can be written in two ways would have two hashes.
    if read.bytes()? == bytes {
        Ok(read)
    } else {
        Err(NoRow::Bytes(NotRead::NotAllowed))
    }
}

fn number(value: &Value) -> Result<Option<ChainSeq>, NotRead> {
    let number: Option<OwnNumber> = Part::take(value)?;
    Ok(number.map(|OwnNumber(seq)| seq))
}

fn take(value: &Value) -> Result<Travels, NotRead> {
    let (which, rest) = case_of(value)?;
    let row = match which {
        1 => {
            let [hash] = parts(rest)?;
            Row::State(Part::take(hash)?)
        }
        2 => {
            let [row] = parts(rest)?;
            let [id, kind, role, role_from, state, ends, out_from, out_at, away, key] =
                fields(row)?;
            Row::Member(MemberRow {
                id: Part::take(id)?,
                kind: Part::take(kind)?,
                role: Part::take(role)?,
                role_from: OwnNumber::take(role_from)?.0,
                state: Part::take(state)?,
                ends: Part::take(ends)?,
                out_from: number(out_from)?,
                out_at: Part::take(out_at)?,
                away: take_away(away)?,
                key: Part::take(key)?,
            })
        }
        3 => {
            let [row] = parts(rest)?;
            let [id, member, key, state, hold, taken_out, out_from] = fields(row)?;
            Row::Device(DeviceRow {
                id: Part::take(id)?,
                member: Part::take(member)?,
                key: Part::take(key)?,
                state: Part::take(state)?,
                hold: Part::take(hold)?,
                taken_out: Part::take(taken_out)?,
                out_from: number(out_from)?,
            })
        }
        4 => {
            let [row] = parts(rest)?;
            let [id, parent, kind, ends, changed] = fields(row)?;
            Row::Group(GroupRow {
                id: Part::take(id)?,
                parent: Part::take(parent)?,
                kind: Part::take(kind)?,
                ends: Part::take(ends)?,
                changed: OwnNumber::take(changed)?.0,
            })
        }
        5 => {
            let [row] = parts(rest)?;
            let [of, member, role, ends] = fields(row)?;
            Row::InGroup(InGroupRow {
                group: Part::take(of)?,
                member: Part::take(member)?,
                role: Part::take(role)?,
                ends: Part::take(ends)?,
            })
        }
        6 => {
            let [name, says] = parts(rest)?;
            return Ok(Travels::Closed {
                name: Part::take(name)?,
                says: Part::take(says)?,
            });
        }
        _ => return Err(NotRead::UnknownCase),
    };
    Ok(Travels::Open(row))
}

/// The hash of what a row says.
fn says(row: &[u8]) -> Hash48 {
    hash48(ROW_DOMAIN, &[row])
}

/// The hash of a leaf: over the name of the row, and the hash of what it says.
fn leaf(name: &Hash48, says: &Hash48) -> Hash {
    let mut both = Vec::with_capacity(96);
    both.extend_from_slice(name.as_bytes());
    both.extend_from_slice(says.as_bytes());
    TreeAlg::Sha384.leaf_hash(&both)
}

/// A row as it travels, its place in the tree, and the hashes beside its way to the root, from the row on
/// upwards.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `TeamRows::show`, `open`, `is_none`; `libs/wire` has it as `ProvenRow`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowWay {
    /// The bytes of the row.
    pub row: Vec<u8>,
    /// Its place, from 0.
    pub place: u64,
    /// The hashes beside the way.
    pub path: Vec<Hash48>,
}

/// What the tree has for a row that somebody asks for.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `TeamRows::show`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    /// The row, with everything it says.
    There(RowWay),
    /// There is none. These are the two closed rows between which it would stand; one of them is missing
    /// when it would be the first or the last row.
    NotThere {
        /// The row before it.
        before: Option<RowWay>,
        /// The row after it.
        after: Option<RowWay>,
    },
}

/// Why a row, or the lack of one, is not shown by this answer. It says "not known", and never that
/// somebody is not in the team.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `open`, `is_none`, `TeamState::rows`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoRow {
    /// The bytes are no row.
    #[error("the bytes are no row of a team: {0}")]
    Bytes(NotRead),
    /// The way does not lead to the root that was signed.
    #[error("the row is not in the signed tree: {0}")]
    Way(ProofError),
    /// The row came closed, and somebody wants to know what it says.
    #[error("the row came without what it says")]
    Closed,
    /// The two rows are no neighbours, or the row that was asked for does not stand between them.
    #[error("the two rows do not stand beside the one that was asked for")]
    NotBeside,
    /// The tree could not be made.
    #[error("the tree over the team could not be made: {0}")]
    Tree(TreeError),
}

impl From<TreeError> for NoRow {
    fn from(error: TreeError) -> NoRow {
        NoRow::Tree(error)
    }
}

/// The tree over all rows of a team at one moment.
///
/// It takes two hashes for each row. A company of 1,000 people with 3,000 devices has some 10,000 rows and
/// a tree in a few hundredths of a second (est.), so a node makes it once for each signed head and keeps it
/// as long as the head.
///
/// Implements planning/architecture.md section 5.9 (`TeamHead::state`).
///
/// Caller: the node (`native/guests.rs`, `native/team_log.rs`); every device of a member, which compares the root
/// with the signed one.
pub struct TeamRows {
    rows: Vec<(Hash48, Row)>,
    tree: Tree<MemStore>,
    root: Hash48,
}

impl core::fmt::Debug for TeamRows {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TeamRows")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl TeamRows {
    /// The tree over these rows, in any order.
    ///
    /// # Errors
    ///
    /// [`NoRow::Tree`].
    ///
    /// Caller: [`TeamState::rows`]; the tests that play a storage that makes up a member.
    pub fn of(rows: impl IntoIterator<Item = Row>) -> Result<TeamRows, NoRow> {
        let mut rows: Vec<(Hash48, Row)> =
            rows.into_iter().map(|row| (row.id().name(), row)).collect();
        rows.sort_by_key(|(name, _)| *name);
        let mut tree = Tree::with_alg(TreeAlg::Sha384, MemStore::new())?;
        for (name, row) in &rows {
            tree.append_hash(leaf(name, &says(&row.bytes()?)))?;
        }
        let root = out_of_tree(&tree.root()?)?;
        Ok(TeamRows { rows, tree, root })
    }

    /// The root, for `TeamHead::state`.
    pub fn root(&self) -> Hash48 {
        self.root
    }

    /// How many rows there are. It goes into an answer beside the ways and nowhere else (see the module).
    pub fn size(&self) -> u64 {
        self.tree.size().0
    }

    /// The row with its way to the root, or its neighbours when it is not there.
    ///
    /// # Errors
    ///
    /// [`NoRow::Tree`].
    pub fn show(&self, id: &RowId) -> Result<Shown, NoRow> {
        let name = id.name();
        let place = self.rows.partition_point(|(other, _)| *other < name);
        let closed = |name: &Hash48, row: &Row| {
            Ok(Travels::Closed {
                name: *name,
                says: says(&row.bytes()?),
            })
        };
        let is_there = self.rows.get(place).is_some_and(|(at, _)| *at == name);
        if is_there {
            let open = |_name: &Hash48, row: &Row| Ok(Travels::Open(row.clone()));
            let way = self.way(place, open)?;
            return way.map(Shown::There).ok_or(NoRow::NotBeside);
        }
        let before = match place.checked_sub(1) {
            Some(before) => self.way(before, closed)?,
            None => None,
        };
        let after = self.way(place, closed)?;
        Ok(Shown::NotThere { before, after })
    }

    /// The row at this place as `travels` writes it, with its way; `None` behind the last row.
    fn way(
        &self,
        place: usize,
        travels: impl FnOnce(&Hash48, &Row) -> Result<Travels, NoRow>,
    ) -> Result<Option<RowWay>, NoRow> {
        let Some((name, row)) = self.rows.get(place) else {
            return Ok(None);
        };
        let index = LeafIndex(place as u64);
        let proof = self.tree.inclusion_proof(index, self.tree.size())?;
        Ok(Some(RowWay {
            row: travels(name, row)?.bytes()?,
            place: index.0,
            path: proof
                .path
                .iter()
                .map(out_of_tree)
                .collect::<Result<_, _>>()?,
        }))
    }
}

/// The tree is made with SHA-384, so its hashes have 48 bytes.
fn out_of_tree(hash: &Hash) -> Result<Hash48, NoRow> {
    <[u8; 48]>::try_from(hash.as_bytes())
        .map(Hash48::from_bytes)
        .map_err(|_| NoRow::Tree(TreeError::HashAlgorithm))
}

/// Whether the way of this row leads to the root, in a tree of `size` rows.
fn leads_to(way: &RowWay, size: u64, root: &Hash48) -> Result<Travels, NoRow> {
    let row = read_row(&way.row)?;
    let proof = InclusionProof {
        index: LeafIndex(way.place),
        size: TreeSize(size),
        path: way
            .path
            .iter()
            .map(|hash| Hash::from(*hash.as_bytes()))
            .collect(),
    };
    let root = Hash::from(*root.as_bytes());
    verify_inclusion(&leaf(&row.name(), &row.says()?), &proof, &root).map_err(NoRow::Way)?;
    Ok(row)
}

/// What a row says that stands in the signed tree.
///
/// # Errors
///
/// [`NoRow`]: it does not stand in the tree with this root, or it came closed.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: azlin-guest-proof.
pub fn open(way: &RowWay, size: u64, root: &Hash48) -> Result<Row, NoRow> {
    match leads_to(way, size, root)? {
        Travels::Open(row) => Ok(row),
        Travels::Closed { .. } => Err(NoRow::Closed),
    }
}

/// Whether these two rows show that the signed tree has no row `id`: they stand beside each other and on
/// both sides of where it would be.
///
/// # Errors
///
/// [`NoRow`]: they do not show it. Then the answer is "not known".
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: azlin-guest-proof.
pub fn is_none(
    id: &RowId,
    before: Option<&RowWay>,
    after: Option<&RowWay>,
    size: u64,
    root: &Hash48,
) -> Result<(), NoRow> {
    let name = id.name();
    let last = size.checked_sub(1).ok_or(NoRow::NotBeside)?;
    let are_neighbours = match (before, after) {
        (Some(before), Some(after)) => before.place.checked_add(1) == Some(after.place),
        (None, Some(after)) => after.place == 0,
        (Some(before), None) => before.place == last,
        // A team has at least the row with the hash of its state.
        (None, None) => false,
    };
    if !are_neighbours {
        return Err(NoRow::NotBeside);
    }
    if let Some(before) = before {
        if leads_to(before, size, root)?.name() >= name {
            return Err(NoRow::NotBeside);
        }
    }
    if let Some(after) = after {
        if leads_to(after, size, root)?.name() <= name {
            return Err(NoRow::NotBeside);
        }
    }
    Ok(())
}

/// Whether these rows say that the member is in the last group of `way` at `now`. The way begins with the
/// group that he is in himself, and each group stands below the next one.
///
/// It has the rules of [`TeamState::is_effective_member`], and a test holds the two together. "No" says that
/// these rows do not show it, because there may be another way: he can be in two groups below the same one.
///
/// Implements planning/architecture.md section 5.12 and section 7.2 ("membership goes up").
///
/// Caller: azlin-guest-proof; the node, before it shows a way.
pub fn is_in(member: &MemberRow, direct: &InGroupRow, way: &[GroupRow], now: Stamp) -> bool {
    let Some(first) = way.first() else {
        return false;
    };
    let is_active =
        member.state == MemberState::Active && member.ends.is_none_or(|ends| now < ends);
    let of_group = GroupFacts::new(first.kind, GroupState::Active, first.ends);
    let until = MemberFacts::new(direct.role, direct.ends).until(&of_group);
    is_active
        && direct.member == member.id
        && direct.group == first.id
        && until.holds_at(now)
        && way.len() <= MAX_GROUP_DEPTH.saturating_add(1)
        && (way.len() == 1 || goes_up(member.role))
        && way
            .iter()
            .zip(way.iter().skip(1))
            .all(|(below, above)| below.parent == Some(above.id))
}

/// Whether these rows say that the member is in this group because everybody is.
///
/// Implements planning/architecture.md section 7.2 (the everyone group).
///
/// Caller: azlin-guest-proof; the node.
pub fn is_in_everyone(member: &MemberRow, everyone: &GroupRow, now: Stamp) -> bool {
    everyone.kind == GroupKind::Everyone
        && member.ends.is_none_or(|ends| now < ends)
        && counts_for_everyone(member.kind, member.state, member.role)
}

fn member_row(member: &Member) -> MemberRow {
    MemberRow {
        id: member.id,
        kind: member.kind,
        role: member.role,
        role_from: member.role_from,
        state: member.state,
        ends: member.app.as_ref().and_then(|app| app.expires_at),
        out_from: member.out_from,
        out_at: member.out_at,
        away: member.away.clone(),
        key: member.keys.as_ref().map(|keys| MemberKeyRow {
            from: member.key_seq,
            id: seal_id(keys),
            state: match member.key_stands {
                KeyStands::InUse => KeyIs::Good,
                KeyStands::Due { .. } => KeyIs::Due,
            },
        }),
    }
}

fn device_row(device: &Device) -> DeviceRow {
    DeviceRow {
        id: device.id,
        member: device.member,
        key: device.keys.signer_id(),
        state: device.state,
        hold: device.hold,
        taken_out: device.revoked_at,
        out_from: device.out_from,
    }
}

impl TeamState {
    /// The row of this member.
    pub fn member_row(&self, id: &MemberId) -> Option<MemberRow> {
        self.member(id).map(member_row)
    }

    /// The row of this group.
    pub fn group_row(&self, id: &GroupId) -> Option<GroupRow> {
        self.groups().get(id).map(|group| self.row_of(group))
    }

    fn row_of(&self, group: &Group) -> GroupRow {
        let facts = self.groups().facts_of(&group.id);
        GroupRow {
            id: group.id,
            parent: group.parent,
            kind: facts.kind,
            ends: facts.end_to_show(),
            changed: group.log_seq,
        }
    }

    /// The row of this direct membership.
    pub fn in_group_row(&self, group: &GroupId, member: &MemberId) -> Option<InGroupRow> {
        let all = self.groups().groups_of(member)?;
        let facts = self.groups().member_facts(group, member);
        all.contains(group).then(|| InGroupRow {
            group: *group,
            member: *member,
            role: facts.role,
            ends: facts.end_to_show(),
        })
    }

    /// Whether the member is in this group or was in it: himself, or through a group that stands below it now. In
    /// the group of everybody is or was every member.
    ///
    /// It goes by the past of the state, which a device that began with a checkpoint does not have. A node has
    /// read the whole log.
    ///
    /// Implements planning/architecture.md section 5.12.
    ///
    /// Caller: azlin-registry (`dispatch/guests.rs`), before a node says anything about somebody in a group.
    pub fn was_in_group(&self, member: &MemberId, group: &GroupId) -> bool {
        let groups = self.groups();
        if groups.kind_of(group) == GroupKind::Everyone {
            return self.member(member).is_some();
        }
        groups.iter().any(|direct| {
            let was_in = self.places_in_group(member, &direct.id).next().is_some();
            let way = || groups.path_from_top(&direct.id);
            was_in && way().is_some_and(|way| way.contains(group))
        })
    }

    /// The tree over this state. For the root in a signed head the state has to be settled to the time of the
    /// head: an order that waits can come to its end without a new entry.
    ///
    /// The past of the state ([`TeamState::at_place`]) is in no row, because a device that began with a
    /// checkpoint does not have it.
    ///
    /// # Errors
    ///
    /// [`NoRow::Tree`].
    ///
    /// Implements planning/architecture.md section 5.9 (`TeamHead::state`).
    ///
    /// Caller: the node, when it signs a head or answers `member_get`; every device of a member.
    pub fn rows(&self) -> Result<TeamRows, NoRow> {
        TeamRows::of(self.each_row())
    }

    /// Every row of this state, in no special order.
    ///
    /// Caller: [`TeamState::rows`]; the tests that change one of them.
    pub fn each_row(&self) -> impl Iterator<Item = Row> + '_ {
        let whole = [Row::State(self.state_hash())];
        let members = self.members().map(|member| Row::Member(member_row(member)));
        let devices = self.devices().map(|device| Row::Device(device_row(device)));
        let groups = self.groups().iter();
        let groups = groups.map(|group| Row::Group(self.row_of(group)));
        let pairs = self.groups().membership_pairs().into_iter();
        let pairs = pairs.filter_map(|(group, member)| self.in_group_row(&group, &member));
        whole
            .into_iter()
            .chain(members)
            .chain(devices)
            .chain(groups)
            .chain(pairs.map(Row::InGroup))
    }
}
