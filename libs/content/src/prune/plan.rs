//! Which packs go, and which are put together.

use core::{cmp::Ordering, fmt};
use std::collections::{BTreeMap, BTreeSet};

use super::live::{Files, LiveChunks};
use crate::{
    dedup::Trusted,
    ids::{ChunkId, PackClass, PackEntry, PackId},
    index::{ChunkIndex, ChunkLoc, EntryAt, NotSaved, PackInfo, PackIs, PackState},
    pack::{PackError, PackGeometry, PackHeader, Padding, MAX_CHUNKS, REPO_PAD},
    units::Percent,
};

/// The most packs that one entry brings or takes out in a cleaning. `head_set` takes 1,025 of each.
pub(super) const MOST_PACKS: usize = 900;

/// How a cleaning works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    /// A pack of which less than this is still needed is put together with others: 50 %.
    pub floor: Percent,
    /// The sizes of the new packs.
    pub geometry: PackGeometry,
    /// How the size of the last new pack is hidden. It is a setting of the space.
    pub padding: Padding,
    /// The most new packs that one cleaning writes: 256, which is about 1 GiB. The rest waits for the next one.
    pub most_new: usize,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            floor: Percent::from_raw(50),
            geometry: PackGeometry::DEFAULT,
            padding: Padding::default(),
            most_new: 256,
        }
    }
}

/// A pack and the chunks of it that are still needed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rest {
    /// The pack.
    pub pack: PackInfo,
    /// Its lines that are still needed, in the order in which they lie there.
    pub lines: Vec<PackEntry>,
}

/// What of a few packs goes into one new pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    /// What the chunks are. Packs of different kinds are not put together.
    pub class: PackClass,
    /// The old packs.
    pub from: Vec<Rest>,
    /// Why it is done.
    pub why: Why,
}

/// Why a new pack is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The new pack is shorter than the old ones together, and they can go.
    Room,
    /// The old packs were taken out, and still a file needs something of them. That happens when two states
    /// of the space were brought together. It is done even when it needs more room.
    Needed,
}

/// What a cleaning will do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The packs in use that no kept version needs.
    pub emptied: BTreeSet<PackId>,
    /// The new packs, in the order in which they are written: first what a file needs, then what gives the
    /// most room.
    pub jobs: Vec<Job>,
    /// How many new packs wait for the next cleaning.
    pub later: usize,
}

/// Why there is no cleaning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoCleaning {
    /// The index and the files belong to different spaces.
    OtherSpace,
    /// The index is newer than the files that were read. Somebody can have added a file meanwhile.
    OldFiles {
        /// The entry that wrote the index.
        index: EntryAt,
        /// The entry whose files were read.
        files: EntryAt,
    },
    /// The index has packs, and no version of any file was handed in.
    NoFiles,
    /// Files need chunks that no pack has. Perhaps the index does not belong to these files. As long as nobody
    /// knows why, no pack goes.
    Missing(BTreeSet<ChunkId>),
    /// New packs cannot have these sizes.
    Sizes(PackError),
    /// The index is too long to be written.
    NotSaved(NotSaved),
}

impl fmt::Display for NoCleaning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoCleaning::OtherSpace => {
                f.write_str("the index and the files belong to different spaces")
            }
            NoCleaning::OldFiles { index, files } => write!(
                f,
                "the index is of entry {index}, and the files were read at entry {files}"
            ),
            NoCleaning::NoFiles => {
                f.write_str("the space has packs, but its list of files came out empty")
            }
            NoCleaning::Missing(chunks) => write!(
                f,
                "{} pieces of files are in no pack, so no pack is deleted",
                chunks.len()
            ),
            NoCleaning::Sizes(why) => write!(f, "the size of new packs is not possible: {why}"),
            NoCleaning::NotSaved(why) => why.fmt(f),
        }
    }
}

impl std::error::Error for NoCleaning {}

/// Where the needed chunks lie: per pack its lines.
type Lines = BTreeMap<PackId, Vec<PackEntry>>;

impl Plan {
    /// Works out what a cleaning does. `index` is the one that belongs to the entry at which `live` was read.
    ///
    /// The packs in `held` are needed by something else than the files. They are not put together with others,
    /// because they would stay beside the new pack.
    ///
    /// `trusted` are the places that this device knows. When a chunk lies in several packs, they decide which of
    /// them stays.
    ///
    /// # Errors
    ///
    /// [`NoCleaning`].
    pub fn new(
        index: &ChunkIndex,
        live: &LiveChunks,
        held: &BTreeSet<PackId>,
        trusted: &Trusted,
        rules: &Rules,
    ) -> Result<Plan, NoCleaning> {
        if index.space() != live.space() {
            return Err(NoCleaning::OtherSpace);
        }
        match index.at() {
            Some(at) if at > live.head() => {
                return Err(NoCleaning::OldFiles {
                    index: at,
                    files: live.head(),
                });
            }
            Some(_) | None => {}
        }
        rules.geometry.validate().map_err(NoCleaning::Sizes)?;
        let in_use = |state: PackState| state == PackState::Live;
        match live.files() {
            Files::NoneSeen if index.packs().any(|(_, state)| in_use(state)) => {
                return Err(NoCleaning::NoFiles);
            }
            Files::NoneSeen | Files::Some | Files::AllGone => {}
        }
        let (kept, taken_out) = where_they_lie(index, live, trusted)?;

        let emptied = index
            .packs()
            .filter(|(info, state)| in_use(*state) && !kept.contains_key(&info.id()))
            .map(|(info, _)| info.id())
            .collect();
        let mut little: Vec<Rest> = kept
            .into_iter()
            .filter_map(|(pack, lines)| rest(index, &pack, lines))
            .filter(|rest| !held.contains(&rest.pack.id()) && rest.is_below(rules.floor))
            .collect();
        // The emptiest first. When there is no room for a whole job, its first packs are done alone.
        little.sort_by(Rest::emptier_first);
        let mut jobs = put_together(little.into_iter(), Why::Room, rules);
        jobs.retain(|job| job.gains(rules));
        jobs.sort_by_key(|job| core::cmp::Reverse(job.gain(rules)));

        let needed = taken_out
            .into_iter()
            .filter_map(|(pack, lines)| rest(index, &pack, lines));
        let mut all = put_together(needed, Why::Needed, rules);
        // What a file needs is written in any case, so it does not count.
        let most = all.len().saturating_add(rules.most_new);
        all.append(&mut jobs);
        let later = all.len().saturating_sub(most);
        all.truncate(most);
        Ok(Plan {
            emptied,
            jobs: all,
            later,
        })
    }
}

/// The place of each needed chunk: in the packs in use, and those that only a pack has that was taken out.
///
/// Two devices can store the same chunk at the same time. One copy is enough, and the others can go, if this device
/// knows the one that stays. If it knows none of them, all stay: the lists of packs come from their members, and one of
/// the copies may be something else. The next cleaning by a device that has stored or opened one of them drops the rest.
fn where_they_lie(
    index: &ChunkIndex,
    live: &LiveChunks,
    trusted: &Trusted,
) -> Result<(Lines, Lines), NoCleaning> {
    let mut in_use = Lines::new();
    let mut taken_out = Lines::new();
    let mut missing = BTreeSet::new();
    for id in live.iter() {
        let mut places: Vec<ChunkLoc> = index.places(id).collect();
        if places.len() > 1 {
            let known = places
                .iter()
                .filter_map(|place| Some((trusted.how(id, place)?, *place)));
            if let Some((_, best)) = known.max_by_key(|(how, _)| *how) {
                places = vec![best];
            }
        }
        for place in &places {
            in_use.entry(place.pack).or_default().push(place.line(*id));
        }
        if !places.is_empty() {
            continue;
        }
        // Only packs have it that were taken out. Some of them may be gone, so all are tried.
        let mut found = false;
        for (place, _) in index.copies(id) {
            found = true;
            taken_out
                .entry(place.pack)
                .or_default()
                .push(place.line(*id));
        }
        if !found {
            missing.insert(*id);
        }
    }
    if missing.is_empty() {
        Ok((in_use, taken_out))
    } else {
        Err(NoCleaning::Missing(missing))
    }
}

fn rest(index: &ChunkIndex, pack: &PackId, mut lines: Vec<PackEntry>) -> Option<Rest> {
    let pack = match index.pack(pack) {
        PackIs::Live(info) | PackIs::Retired { info, .. } => *info,
        PackIs::Gone { .. } | PackIs::NotListed => return None,
    };
    lines.sort_unstable_by_key(|line| line.offset);
    Some(Rest { pack, lines })
}

impl Rest {
    /// The bytes of its chunks.
    pub(super) fn needed(&self) -> u64 {
        self.lines
            .iter()
            .map(|line| u64::from(line.length.get()))
            .sum()
    }

    /// Less of this pack is needed than of the other one, for its length.
    fn emptier_first(&self, other: &Rest) -> Ordering {
        let part = |this: &Rest, of: &Rest| {
            let len = u128::from(of.pack.len.get());
            u128::from(this.needed()).saturating_mul(len)
        };
        part(self, other).cmp(&part(other, self))
    }

    fn is_below(&self, floor: Percent) -> bool {
        let of_100 = self.needed().saturating_mul(100);
        of_100 < u64::from(self.pack.len.get()).saturating_mul(u64::from(floor.get()))
    }
}

impl Job {
    /// The length of the old packs together.
    #[must_use]
    pub fn old_len(&self) -> u64 {
        old_len(&self.from)
    }

    /// The most that the new pack can have, with its padding.
    fn new_len(&self, rules: &Rules) -> u64 {
        self.padded(
            self.from.iter().map(Rest::needed).sum(),
            self.from.iter().map(|rest| rest.lines.len()).sum(),
            rules,
        )
    }

    /// The most that a new pack of this kind can have with so many bytes of so many chunks.
    pub(super) fn padded(&self, body: u64, lines: usize, rules: &Rules) -> u64 {
        let plain = plain_len(body, lines);
        let target = u64::from(rules.geometry.target.get());
        let up_to_step = |step: u32| {
            plain
                .div_ceil(u64::from(step.max(1)))
                .saturating_mul(u64::from(step.max(1)))
                .min(target)
        };
        let padded = match (rules.padding, self.class) {
            (Padding::None, _) => plain,
            (Padding::Buckets, PackClass::Repository) => up_to_step(REPO_PAD.get()),
            (Padding::Buckets, PackClass::Content | PackClass::Derived) => {
                up_to_step(rules.geometry.pad_step.get())
            }
            (Padding::Full, _) => target,
        };
        padded.max(plain)
    }

    /// The room that the job gives.
    fn gain(&self, rules: &Rules) -> u64 {
        self.old_len().saturating_sub(self.new_len(rules))
    }

    /// A small pack alone would be copied into one of the same size, again and again. So a job has to give
    /// room.
    fn gains(&self, rules: &Rules) -> bool {
        self.gain(rules) > 0
    }
}

pub(super) fn old_len(from: &[Rest]) -> u64 {
    from.iter().map(|rest| u64::from(rest.pack.len.get())).sum()
}

/// The most that a pack with this content has without padding.
fn plain_len(body: u64, lines: usize) -> u64 {
    /// What the sealed list of a pack has besides its lines, and what each line has at most.
    const LIST: u64 = 96;
    const LINE: u64 = 28;
    let lines = u64::try_from(lines).unwrap_or(u64::MAX);
    (PackHeader::LEN as u64)
        .saturating_add(body)
        .saturating_add(LIST)
        .saturating_add(lines.saturating_mul(LINE))
}

/// Groups of packs whose needed chunks fit one new pack together.
fn put_together(rests: impl Iterator<Item = Rest>, why: Why, rules: &Rules) -> Vec<Job> {
    let most_lines = usize::try_from(rules.geometry.max_chunks.min(MAX_CHUNKS)).unwrap_or(1);
    let target = u64::from(rules.geometry.target.get());
    let mut jobs = Vec::new();
    // For each kind the job that is not full yet, and the chunks in it.
    let mut open: BTreeMap<PackClass, (Job, BTreeSet<ChunkId>)> = BTreeMap::new();
    for rest in rests {
        let class = rest.pack.class;
        let (job, has) = open.entry(class).or_insert_with(|| {
            let from = Vec::new();
            (Job { class, from, why }, BTreeSet::new())
        });
        let lines = |rests: &[Rest]| rests.iter().map(|rest| rest.lines.len()).sum::<usize>();
        let bytes = |rests: &[Rest]| rests.iter().map(Rest::needed).sum::<u64>();
        let lines_then = lines(&job.from).saturating_add(rest.lines.len());
        let bytes_then = bytes(&job.from).saturating_add(rest.needed());
        // A pack has a chunk only once. Two copies of one chunk go into different new packs.
        let twice = rest.lines.iter().any(|line| has.contains(&line.id));
        let fits = !twice
            && job.from.len() < MOST_PACKS
            && lines_then <= most_lines
            && plain_len(bytes_then, lines_then) <= target;
        if !fits && !job.from.is_empty() {
            let from = core::mem::take(&mut job.from);
            jobs.push(Job { class, from, why });
            has.clear();
        }
        has.extend(rest.lines.iter().map(|line| line.id));
        job.from.push(rest);
    }
    let open = open.into_values().map(|(job, _)| job);
    jobs.extend(open.filter(|job| !job.from.is_empty()));
    jobs
}
