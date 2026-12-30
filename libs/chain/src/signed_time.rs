//! A time that a device can believe (planning/architecture.md section 2.4 and section 5.9 "at most 10
//! minutes before").
//!
//! An example. The battery of a laptop was empty and its clock is two days behind. A server shows it a head
//! of the day before yesterday, and by the laptop's own clock that one is fresh. So a device decides nothing
//! by the clock on its wall. It draws 32 random bytes and asks. The metadata group puts the questions of
//! that moment into a tree and signs the time together with the root. The device finds its own bytes in the
//! tree, so the answer was made after its question.
//!
//! From then on the device counts on with a clock that only runs forward ([`Running`]). It counts from its question
//! and not from the answer. Another example: a server takes the question at eight, has the time signed, and hands the
//! answer over at eleven. The device then thinks that it is two, and asks again for whatever looks too old. If it
//! counted from the answer, it would think that it is eight, and the head of five to eight would be new.

use azlin_cbor::{Limits, Value};
use azlin_merkle::{
    verify_inclusion, Hash, InclusionProof, LeafIndex, MemStore, Tree, TreeAlg, TreeError, TreeSize,
};
use azlin_regbase::written::{fields, group};
use azlin_regbase::{MetaGroupId, NotRead, Written};
use azlin_seams::{mutant, Domain, Hash48, Span, Stamp};

use crate::fresh::HEAD_AGE_MOST;
use crate::signed::{Document, DocumentVerifier, NoDocument, NotByTheGroup, Signed, TIME_V1};
use crate::text;

/// The most hashes on the way from a question to the root: a million questions in one signature.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: the check of a `TimeAnswer`, and its reader in libs/wire.
pub const TIME_PATH_MOST: usize = 20;

/// The most questions in one tree. With more of them the way to the root would be longer than
/// [`TIME_PATH_MOST`].
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `TimeQuestions::new`, the reader of a `SignedTime`.
pub const TIME_QUESTIONS_MOST: u64 = 1 << TIME_PATH_MOST;

/// What a device sends when it asks for the time: 32 bytes that it has just drawn.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp).
///
/// Caller: the client, with `ping`; the metadata group, which puts it into the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TimeQuestion([u8; TimeQuestion::LEN]);

impl TimeQuestion {
    /// The number of bytes.
    pub const LEN: usize = 32;

    /// The question with these bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; TimeQuestion::LEN]) -> TimeQuestion {
        TimeQuestion(bytes)
    }

    /// The bytes of the question.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; TimeQuestion::LEN] {
        &self.0
    }
}

/// So long a device counts on from one signed time. Then it asks again.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp).
///
/// Caller: `GroupTime::at`.
pub const TIME_LASTS: Span = Span::hours(12);

/// A reading of a clock that only runs forward: how long the computer has been running, **with the time in which it
/// slept**. It is `CLOCK_BOOTTIME` on Linux and Android, `mach_continuous_time` on a Mac and an iPhone, and
/// `QueryInterruptTime` on Windows. `std::time::Instant` is no such clock on Linux and on a Mac: it stands still while
/// the computer sleeps, and after three days in a bag the head of three days ago would be new.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp).
///
/// Caller: the client reads the clock, for `AskedTime` and for `Proven::fresh`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Running(Span);

impl Running {
    /// So long after the computer was started.
    #[must_use]
    pub const fn since_the_start(by: Span) -> Running {
        Running(by)
    }
}

/// A question that this device has drawn, and when that was.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp).
///
/// Caller: the client, which keeps it until the answer is here; `TimeAnswer::check`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AskedTime {
    question: TimeQuestion,
    at: Running,
}

impl AskedTime {
    /// `question` was drawn at `at`. The clock is read before the question leaves the device, never when the answer
    /// is here.
    #[must_use]
    pub const fn new(question: TimeQuestion, at: Running) -> AskedTime {
        AskedTime { question, at }
    }

    /// The question, to send it.
    #[must_use]
    pub const fn question(&self) -> TimeQuestion {
        self.question
    }
}

/// The time, as a metadata group signs it for everybody who asked at that moment.
///
/// In the signed text the fields have the numbers 1 to 4, in the order that they have here.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp).
///
/// Caller: `TimeAnswer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SignedTime {
    /// The metadata group that says it.
    pub group: MetaGroupId,
    /// The leader's time.
    pub time: Stamp,
    /// How many questions the tree has.
    pub rows: TreeSize,
    /// The root of the SHA-384 tree over the questions.
    pub root: Hash48,
}

/// What one device gets: the signed time, and the way from its question to the root.
///
/// Implements planning/architecture.md section 2.4.
///
/// Caller: the answer to `ping`; the client, which checks it against its [`AskedTime`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeAnswer {
    /// The signed time.
    pub time: Signed<SignedTime>,
    /// The place of the question in the tree.
    pub place: LeafIndex,
    /// The hashes beside the way from the question to the root, at most [`TIME_PATH_MOST`].
    pub path: Vec<Hash48>,
}

/// The time by the clock of a metadata group, as a device knows it while its program runs. Only
/// [`TimeAnswer::check`] makes one, so the clock on the wall of the computer cannot be taken for it.
///
/// It has no bytes, and nobody writes it to the disk. Each answer is made after its question, so an old answer is
/// noticed without it. And an answer from the year 2100, by a group whose clock was wrong for an hour, would lock the
/// device out for good if the disk kept it.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp) and section 5.9 (at most 10
/// minutes before).
///
/// Caller: `Proven::fresh`; the client keeps the latest one of each group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GroupTime {
    group: MetaGroupId,
    /// What was signed. It was at least so late when the question was drawn.
    time: Stamp,
    asked: Running,
}

impl GroupTime {
    /// The group whose clock it is.
    #[must_use]
    pub fn group(&self) -> MetaGroupId {
        self.group
    }

    /// The time at this reading of the clock. It can be too late, by as long as the answer took, and never too early.
    ///
    /// # Errors
    ///
    /// [`AskAgain`].
    pub fn at(&self, now: Running) -> Result<Stamp, AskAgain> {
        let passed = now
            .0
            .checked_sub(self.asked.0)
            .ok_or(AskAgain::ClockWentBack)?;
        if passed > TIME_LASTS && !mutant!("chain_time_lasts_for_good") {
            return Err(AskAgain::TooLongAgo);
        }
        if mutant!("chain_time_stands_still") {
            return Ok(self.time);
        }
        self.time
            .checked_add(passed)
            .ok_or(AskAgain::ClockWentBack)
    }
}

/// Why a signed time from before says nothing about now. The device asks for a new one.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp).
///
/// Caller: `GroupTime::at`, `NotFresh`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum AskAgain {
    /// It was signed more than [`TIME_LASTS`] ago. The clocks of two computers drift apart.
    #[error("the last signed time is too long ago")]
    TooLongAgo,
    /// The clock that only runs forward shows less than before, so it was started anew, or it is none of these.
    #[error("the clock of this computer that only runs forward went back")]
    ClockWentBack,
}

impl Document for SignedTime {
    const DOMAIN: Domain = TIME_V1;
    const LIMITS: Limits = text::SMALL;

    fn signed_at(&self) -> Stamp {
        self.time
    }

    fn obeys(&self) -> Result<(), NoDocument> {
        match self.rows.0 {
            0 => Err(NoDocument::NotAllowed),
            1..=TIME_QUESTIONS_MOST => text::something(&self.root),
            _ => Err(NoDocument::TooLong),
        }
    }

    fn to_value(&self) -> Value {
        group([
            Value::Uint(u64::from(self.group.get())),
            Value::Uint(self.time.as_secs()),
            Value::Uint(self.rows.0),
            self.root.to_value(),
        ])
    }

    fn from_value(value: &Value) -> Result<SignedTime, NoDocument> {
        let [from, time, rows, root] = fields(value)?;
        let from = u16::try_from(text::number(from)?).map_err(|_| NotRead::OverLimit)?;
        Ok(SignedTime {
            group: MetaGroupId::new(from),
            time: Stamp::from_secs(text::number(time)?),
            rows: TreeSize(text::number(rows)?),
            root: Hash48::from_value(root)?,
        })
    }
}

/// Why an answer to a [`TimeQuestion`] says nothing about the time.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp).
///
/// Caller: `TimeAnswer::check`; the client then says "cannot tell yet", and never "nothing new".
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TimeRefusal {
    /// The way to the root is longer than [`TIME_PATH_MOST`].
    #[error("the way to the root is longer than {} hashes", TIME_PATH_MOST)]
    PathTooLong,
    /// Another metadata group signed it than the one that was asked. Each group speaks for its own accounts, so
    /// the clock of one that was broken into moves nobody else's time.
    #[error("the group {asked:?} was asked for the time, and the group {says:?} answers")]
    OtherGroup {
        /// The group that was asked.
        asked: MetaGroupId,
        /// The group in the answer.
        says: MetaGroupId,
    },
    /// The metadata group did not sign it, or its key is not known here.
    #[error("{0}")]
    NotSigned(#[from] NotByTheGroup),
    /// The question of this device is not in the tree. The answer is an old one, or it was made for another
    /// device.
    #[error("the time was signed for another question")]
    OtherQuestion,
    /// By a time that this group has signed before it is more than ten minutes later ([`HEAD_AGE_MOST`]): the clocks of
    /// its servers differ. The device says so and asks another server. Nobody is locked out by it, because the later
    /// time is gone with the program.
    #[error(
        "the clocks of the servers differ: by one it is {known:?}, and this one says {says:?}"
    )]
    Earlier {
        /// How late it is by the earlier answer.
        known: Stamp,
        /// The time in the answer.
        says: Stamp,
    },
}

impl TimeAnswer {
    /// The time, when the metadata group `group` signed it after this device drew its question. It is the group
    /// that the device asked. `known` is the latest time of this group since the program was started, `None` when
    /// there is none.
    ///
    /// The clocks of two servers never show the same second. When the new time lies up to ten minutes behind the known
    /// one, the later one goes on.
    ///
    /// # Errors
    ///
    /// [`TimeRefusal`].
    pub fn check(
        &self,
        asked: &AskedTime,
        group: MetaGroupId,
        known: Option<GroupTime>,
        by: DocumentVerifier<'_>,
    ) -> Result<GroupTime, TimeRefusal> {
        if self.path.len() > TIME_PATH_MOST {
            return Err(TimeRefusal::PathTooLong);
        }
        let says = self.time.told();
        if says.group != group && !mutant!("chain_time_of_another_group_accepted") {
            return Err(TimeRefusal::OtherGroup {
                asked: group,
                says: says.group,
            });
        }
        by.of_group(group, &self.time)?;
        let proof = InclusionProof {
            index: self.place,
            size: says.rows,
            path: self.path.iter().map(in_tree).collect::<Result<_, _>>()?,
        };
        let leaf = TreeAlg::Sha384.leaf_hash(asked.question.as_bytes());
        verify_inclusion(&leaf, &proof, &in_tree(&says.root)?)
            .map_err(|_| TimeRefusal::OtherQuestion)?;
        // When the known time does not reach to this question, what was signed then still holds: it is not earlier now.
        let known = known
            .filter(|known| known.group == group)
            .map(|known| known.at(asked.at).unwrap_or(known.time));
        let behind = known.and_then(|known| known.elapsed_since(says.time));
        match (known, behind) {
            (Some(known), Some(by)) if by > HEAD_AGE_MOST => Err(TimeRefusal::Earlier {
                known,
                says: says.time,
            }),
            (known, _) => Ok(GroupTime {
                group,
                time: known.map_or(says.time, |known| known.max(says.time)),
                asked: asked.at,
            }),
        }
    }
}

fn in_tree(hash: &Hash48) -> Result<Hash, TimeRefusal> {
    // 48 bytes are always a hash of this tree.
    Hash::new(TreeAlg::Sha384, hash.as_bytes()).map_err(|_| TimeRefusal::OtherQuestion)
}

/// Why no time can be signed for some questions.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit).
///
/// Caller: `TimeQuestions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoTime {
    /// Nobody has asked.
    #[error("nobody has asked for the time")]
    NoQuestion,
    /// More than [`TIME_QUESTIONS_MOST`] at once.
    #[error("more than {} questions at once", TIME_QUESTIONS_MOST)]
    TooMany,
    /// The tree cannot be made or read.
    #[error("no tree over the questions: {0}")]
    Tree(TreeError),
    /// The signed time is not the one of these questions.
    #[error("the signed time belongs to other questions")]
    OtherQuestions,
}

impl From<TreeError> for NoTime {
    fn from(why: TreeError) -> NoTime {
        NoTime::Tree(why)
    }
}

/// The questions of one moment. The metadata group makes the tree over them, signs one time for all, and gives
/// each device its own way to the root.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp).
///
/// Caller: the metadata group, for `ping`; the tests of the client.
pub struct TimeQuestions {
    tree: Tree<MemStore>,
    root: Hash48,
}

impl TimeQuestions {
    /// The tree over these questions, in the order in which they came.
    ///
    /// # Errors
    ///
    /// [`NoTime::NoQuestion`], [`NoTime::TooMany`].
    pub fn new<'a>(
        questions: impl IntoIterator<Item = &'a TimeQuestion>,
    ) -> Result<TimeQuestions, NoTime> {
        let mut tree = Tree::with_alg(TreeAlg::Sha384, MemStore::new())?;
        for question in questions {
            if tree.size().0 >= TIME_QUESTIONS_MOST {
                return Err(NoTime::TooMany);
            }
            tree.append(question.as_bytes())?;
        }
        if tree.size().0 == 0 {
            return Err(NoTime::NoQuestion);
        }
        let root = out_of_tree(&tree.root()?)?;
        Ok(TimeQuestions { tree, root })
    }

    /// What the group signs.
    #[must_use]
    pub fn time(&self, group: MetaGroupId, time: Stamp) -> SignedTime {
        SignedTime {
            group,
            time,
            rows: self.tree.size(),
            root: self.root,
        }
    }

    /// The answers for all questions, in the order in which they came.
    ///
    /// # Errors
    ///
    /// [`NoTime::OtherQuestions`] when `time` was not made by [`TimeQuestions::time`] of this value.
    pub fn answers(&self, time: &Signed<SignedTime>) -> Result<Vec<TimeAnswer>, NoTime> {
        (0..self.tree.size().0)
            .map(|place| self.answer(LeafIndex(place), time))
            .collect()
    }

    /// The answer for the question that came at this place, counted from 0.
    ///
    /// # Errors
    ///
    /// [`NoTime::OtherQuestions`] when `time` was not made by [`TimeQuestions::time`] of this value;
    /// [`NoTime::Tree`] when there is no question at this place.
    pub fn answer(
        &self,
        place: LeafIndex,
        time: &Signed<SignedTime>,
    ) -> Result<TimeAnswer, NoTime> {
        if time.told().root != self.root || time.told().rows != self.tree.size() {
            return Err(NoTime::OtherQuestions);
        }
        let proof = self.tree.inclusion_proof(place, self.tree.size())?;
        Ok(TimeAnswer {
            time: time.clone(),
            place,
            path: proof
                .path
                .iter()
                .map(out_of_tree)
                .collect::<Result<_, _>>()?,
        })
    }
}

fn out_of_tree(hash: &Hash) -> Result<Hash48, NoTime> {
    // The tree was made with SHA-384, so its hashes have 48 bytes.
    <[u8; 48]>::try_from(hash.as_bytes())
        .map(Hash48::from_bytes)
        .map_err(|_| NoTime::OtherQuestions)
}
