//! Numbers: the `#412` of an item that was born in Azlin (brief section 4.2).
//!
//! An item imported from a forge keeps the forge's number (it is in its Create op). An item born
//! here has only a short id (`#a3f9c`, [`crate::ops::short_id`]) until a number is CLAIMED. The
//! claims live on one linear chain, `refs/azlin/numbers`, whose commits only ever add files:
//!
//! ```text
//! n/0000000413.<entity id>.cbor    one file per claim; the name holds the number and the entity,
//!                                  the content holds who claimed it and when
//! ```
//!
//! Two clients cannot claim one number: the chain lives on the home remote and a push that is not a
//! fast-forward is refused. The loser fetches, sees the number is taken and takes the next one.
//! So a number is final the moment its push is accepted, and it is shown to nobody before that:
//! there is no "unpublished number" that could change later. Offline, the short id shows and
//! nothing is lost while waiting.
//!
//! A repository whose home is this very clone (no remote) uses [`ShardStore::assign_numbers_local`].
//!
//! Numbers of imported items are not on the chain. A caller that knows the highest imported number
//! passes it as `floor`, so a new number is always above it. Should two files ever hold one number
//! (two chains merged by hand), [`NumberTable::conflicts`] lists them and
//! [`NumberTable::entity_at`] answers with the smallest entity id, on every device alike.
//!
//! Input limits: a number is at most [`MAX_NUMBER`] (a bigger floor is refused with
//! [`StoreError::Limit`]); a call claims at most [`MAX_WANTS`] items; a file that is no claim is
//! skipped and listed.

use std::collections::{BTreeMap, BTreeSet};

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits, Value};

use crate::algs::HashId;
use crate::ops::{
    hash_from_value, hash_to_value, id_text, parse_id_text, EntityKind, OpsError, FORMAT,
};
use crate::store::{
    CommitId, FileEntry, ShardRepo, ShardStore, StoreError, MAX_ATTEMPTS, MAX_SYNC_ROUNDS,
};

/// The ref of the chain.
pub const NUMBERS_REF: &str = "refs/azlin/numbers";
/// The biggest number: ten digits, so the file names sort as numbers do.
pub const MAX_NUMBER: u64 = 9_999_999_999;
/// The most items one call claims numbers for.
pub const MAX_WANTS: usize = 100_000;
/// The longest author text of a claim.
const MAX_AUTHOR_LEN: usize = 256;

/// An item that wants a number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub entity: HashId,
    pub kind: EntityKind,
    /// Who asks (an identity id).
    pub author: String,
}

/// What a claim file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub number: u64,
    pub entity: HashId,
    pub kind: EntityKind,
    pub author: String,
    pub at_ms: u64,
}

/// The path of a claim file.
#[must_use]
pub fn claim_path(number: u64, entity: &HashId) -> String {
    format!("n/{number:010}.{}.cbor", id_text(entity))
}

/// The number and entity of a claim file's path; `None` for anything else.
#[must_use]
pub fn parse_claim_path(path: &str) -> Option<(u64, HashId)> {
    let name = path.strip_prefix("n/")?.strip_suffix(".cbor")?;
    let (number, entity) = name.split_once('.')?;
    if number.len() != 10 || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: u64 = number.parse().ok()?;
    if number == 0 {
        return None;
    }
    Some((number, parse_id_text(entity)?))
}

impl Claim {
    fn to_bytes(&self) -> Result<Vec<u8>, OpsError> {
        let value = IntMapBuilder::new()
            .put(1, Value::Uint(FORMAT))
            .put(2, Value::Uint(self.number))
            .put(3, hash_to_value(&self.entity))
            .put(4, Value::Uint(self.kind.code()))
            .put(5, Value::Text(self.author.clone()))
            .put(6, Value::Uint(self.at_ms))
            .build()?;
        Ok(encode(&value, &Limits::OBJECT)?)
    }

    /// A claim from the bytes of its file.
    ///
    /// # Errors
    ///
    /// The codec's refusal or a wrong shape.
    pub fn from_bytes(bytes: &[u8]) -> Result<Claim, OpsError> {
        let value = decode(bytes, &Limits::OBJECT)?;
        let mut m = IntMap::new(&value)?;
        let format = m.req_u64(1)?;
        if format != FORMAT {
            return Err(OpsError::Format(format));
        }
        let number = m.req_u64(2)?;
        let entity = hash_from_value(m.req_value(3)?)?;
        let kind = EntityKind::from_code(m.req_u64(4)?)?;
        let author = m.req_text(5)?.to_string();
        let at_ms = m.req_u64(6)?;
        m.finish()?;
        Ok(Claim {
            number,
            entity,
            kind,
            author,
            at_ms,
        })
    }
}

/// Who holds which number, read from the paths of the chain's tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NumberTable {
    by_number: BTreeMap<u64, BTreeSet<HashId>>,
    by_entity: BTreeMap<HashId, u64>,
    /// Files of the tree that are no claims.
    pub skipped: Vec<String>,
}

impl NumberTable {
    /// The table of a tree's files.
    #[must_use]
    pub fn from_files(files: &[FileEntry]) -> NumberTable {
        let mut table = NumberTable::default();
        for file in files {
            match parse_claim_path(&file.path) {
                Some((number, entity)) => {
                    table
                        .by_number
                        .entry(number)
                        .or_default()
                        .insert(entity.clone());
                    let slot = table.by_entity.entry(entity).or_insert(number);
                    *slot = (*slot).min(number);
                }
                None => table.skipped.push(file.path.clone()),
            }
        }
        table
    }

    /// The number an entity holds (the smallest, should it hold several).
    #[must_use]
    pub fn number_of(&self, entity: &HashId) -> Option<u64> {
        self.by_entity.get(entity).copied()
    }

    /// The entity that holds a number (the smallest id, should two hold it).
    #[must_use]
    pub fn entity_at(&self, number: u64) -> Option<&HashId> {
        self.by_number
            .get(&number)
            .and_then(|set| set.iter().next())
    }

    /// The numbers more than one entity holds.
    #[must_use]
    pub fn conflicts(&self) -> Vec<(u64, Vec<HashId>)> {
        self.by_number
            .iter()
            .filter(|(_, set)| set.len() > 1)
            .map(|(n, set)| (*n, set.iter().cloned().collect()))
            .collect()
    }

    /// How many numbers are taken.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_number.len()
    }

    /// Whether no number is taken.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_number.is_empty()
    }

    /// The highest number taken (0 for none).
    #[must_use]
    pub fn highest(&self) -> u64 {
        self.by_number.keys().next_back().copied().unwrap_or(0)
    }

    /// The next free number above the chain and above `floor`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Limit`] when it would pass [`MAX_NUMBER`].
    pub fn next_above(&self, floor: u64) -> Result<u64, StoreError> {
        let next = self.highest().max(floor).saturating_add(1);
        if next > MAX_NUMBER {
            return Err(StoreError::Limit(format!("numbers above {MAX_NUMBER}")));
        }
        Ok(next)
    }
}

/// What one call to assign numbers did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Assigned {
    /// One entry per distinct entity asked for, in the order asked: the number it holds.
    pub numbers: Vec<(HashId, u64)>,
    /// How many of them were claimed now (the others held a number already).
    pub claimed: usize,
    /// Rounds of fetch, claim and push.
    pub rounds: usize,
}

/// What a round plans: the files to add (name and bytes) and the number each entity gets.
type Planned = (Vec<(String, Vec<u8>)>, Vec<(HashId, u64)>);

/// The files to add and the numbers for `wants` on top of `table`.
fn plan(
    table: &NumberTable,
    wants: &[Want],
    floor: u64,
    now_ms: u64,
) -> Result<Planned, StoreError> {
    if wants.len() > MAX_WANTS {
        return Err(StoreError::Limit(format!(
            "more than {MAX_WANTS} numbers at once"
        )));
    }
    let mut next = table.next_above(floor)?;
    let mut add = Vec::new();
    let mut numbers: Vec<(HashId, u64)> = Vec::new();
    for want in wants {
        if numbers.iter().any(|(e, _)| *e == want.entity) {
            continue;
        }
        if let Some(n) = table.number_of(&want.entity) {
            numbers.push((want.entity.clone(), n));
            continue;
        }
        if next > MAX_NUMBER {
            return Err(StoreError::Limit(format!("numbers above {MAX_NUMBER}")));
        }
        let claim = Claim {
            number: next,
            entity: want.entity.clone(),
            kind: want.kind,
            author: want.author.chars().take(MAX_AUTHOR_LEN).collect(),
            at_ms: now_ms,
        };
        add.push((claim_path(next, &want.entity), claim.to_bytes()?));
        numbers.push((want.entity.clone(), next));
        next += 1;
    }
    Ok((add, numbers))
}

impl<R: ShardRepo> ShardStore<R> {
    fn numbers_at(&self, tip: Option<&CommitId>) -> Result<NumberTable, StoreError> {
        Ok(NumberTable::from_files(&self.files_of(tip)?))
    }

    /// The numbers of this clone's copy of the chain.
    ///
    /// # Errors
    ///
    /// What the repository says.
    pub fn numbers(&self) -> Result<NumberTable, StoreError> {
        let tip = self.repo.ref_tip(NUMBERS_REF)?;
        self.numbers_at(tip.as_ref())
    }

    /// One claim, with who made it and when.
    ///
    /// # Errors
    ///
    /// [`StoreError::Missing`] when the number is not on the chain; the codec's refusal.
    pub fn claim_of(&self, number: u64) -> Result<Claim, StoreError> {
        let tip = self.repo.ref_tip(NUMBERS_REF)?;
        let files = self.files_of(tip.as_ref())?;
        let file = files
            .iter()
            .filter(|f| parse_claim_path(&f.path).is_some_and(|(n, _)| n == number))
            .min_by(|a, b| a.path.cmp(&b.path))
            .ok_or_else(|| StoreError::Missing(format!("number {number}")))?;
        let bytes = self.repo.read_blobs(std::slice::from_ref(&file.blob))?;
        let bytes = bytes
            .first()
            .ok_or_else(|| StoreError::Missing(format!("number {number}")))?;
        Ok(Claim::from_bytes(bytes)?)
    }

    /// Claims numbers in a repository whose home is this clone: no remote, one writer. A number
    /// already held is returned again, so asking twice is harmless.
    ///
    /// # Errors
    ///
    /// [`StoreError::Limit`], [`StoreError::Busy`], or what the repository says.
    pub fn assign_numbers_local(
        &mut self,
        wants: &[Want],
        floor: u64,
        now_ms: u64,
    ) -> Result<Assigned, StoreError> {
        for round in 1..=MAX_ATTEMPTS {
            let tip = self.repo.ref_tip(NUMBERS_REF)?;
            let table = self.numbers_at(tip.as_ref())?;
            let (add, numbers) = plan(&table, wants, floor, now_ms)?;
            if add.is_empty() {
                return Ok(Assigned {
                    numbers,
                    claimed: 0,
                    rounds: round,
                });
            }
            match self.repo.commit_add(
                NUMBERS_REF,
                tip.as_ref(),
                &[],
                &add,
                &format!("azlin: {} numbers", add.len()),
            ) {
                Ok(_) => {
                    return Ok(Assigned {
                        numbers,
                        claimed: add.len(),
                        rounds: round,
                    })
                }
                Err(StoreError::Moved) => {}
                Err(e) => return Err(e),
            }
        }
        Err(StoreError::Busy(NUMBERS_REF.to_string()))
    }

    /// Claims numbers on the chain of the remote `remote`: fetch, take the next free numbers on top
    /// of the remote's tip, push. If the remote refuses (somebody was first), again from the
    /// fetch, so the numbers are the next free ones. A claim this clone made earlier and never
    /// published is dropped when the remote's chain is somewhere else.
    ///
    /// # Errors
    ///
    /// [`StoreError::Limit`], [`StoreError::Busy`] after [`MAX_SYNC_ROUNDS`] refused pushes, or
    /// what the repository says.
    pub fn assign_numbers(
        &mut self,
        remote: &str,
        wants: &[Want],
        floor: u64,
        now_ms: u64,
    ) -> Result<Assigned, StoreError> {
        for round in 1..=MAX_SYNC_ROUNDS {
            let tips = self.repo.fetch(remote)?;
            let theirs = tips
                .iter()
                .find(|(name, _)| name == NUMBERS_REF)
                .map(|(_, tip)| tip.clone());
            let mine = self.repo.ref_tip(NUMBERS_REF)?;
            let base = match (&theirs, &mine) {
                (Some(t), m) if m.as_ref() != Some(t) => {
                    match self.repo.set_ref(NUMBERS_REF, m.as_ref(), t) {
                        Ok(()) => theirs.clone(),
                        Err(StoreError::Moved) => continue,
                        Err(e) => return Err(e),
                    }
                }
                (Some(_), _) => theirs.clone(),
                (None, _) => mine.clone(),
            };
            let table = self.numbers_at(base.as_ref())?;
            let (add, numbers) = plan(&table, wants, floor, now_ms)?;
            if !add.is_empty() {
                match self.repo.commit_add(
                    NUMBERS_REF,
                    base.as_ref(),
                    &[],
                    &add,
                    &format!("azlin: {} numbers", add.len()),
                ) {
                    Ok(_) => {}
                    Err(StoreError::Moved) => continue,
                    Err(e) => return Err(e),
                }
            }
            let published = add.is_empty() && base == theirs;
            if published {
                return Ok(Assigned {
                    numbers,
                    claimed: 0,
                    rounds: round,
                });
            }
            let refused = self.repo.push(remote, &[NUMBERS_REF.to_string()])?;
            if refused.is_empty() {
                return Ok(Assigned {
                    numbers,
                    claimed: add.len(),
                    rounds: round,
                });
            }
        }
        Err(StoreError::Busy(NUMBERS_REF.to_string()))
    }

    /// After a fetch: the chain follows the remote's. This clone only ever holds a claim that is
    /// published (a failed push is undone at the next fetch), so a ref that is not the remote's tip
    /// is set to it.
    pub(crate) fn follow_numbers(&mut self, tips: &[(String, CommitId)]) -> Result<(), StoreError> {
        let Some((_, theirs)) = tips.iter().find(|(name, _)| name == NUMBERS_REF) else {
            return Ok(());
        };
        let mine = self.repo.ref_tip(NUMBERS_REF)?;
        if mine.as_ref() == Some(theirs) {
            return Ok(());
        }
        // A claim of ours that the remote does not have is dropped: it was never final.
        match self.repo.set_ref(NUMBERS_REF, mine.as_ref(), theirs) {
            Ok(()) | Err(StoreError::Moved) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
#[path = "numbers_test.rs"]
mod numbers_test;
