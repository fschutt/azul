//! The list beside the copies, written into the copy and read again.

use azlin_erasure::Who;
use azlin_regbase::{DayStart, DeviceId, LeaderTime};
use azlin_teamlog::EntitlementVersion;

use super::*;
use crate::s3d::offsite::tests::{beside, dav_server, Shared};
use crate::s3d::offsite::GroupDir;

const KEY: [u8; 32] = [7; 32];
/// The day of the snapshot.
pub(in crate::s3d) const SNAPSHOT: u64 = 20_000;

fn at(day: u64) -> DayStart {
    DayStart::of(LeaderTime::from_secs(day * 86_400 + 40_000))
}

fn noon(day: u64) -> UnixSecs {
    UnixSecs::new(i64::try_from(day * 86_400 + 43_200).unwrap())
}

fn account(number: u8) -> AccountId {
    AccountId::from_bytes([number; 16])
}

/// The phone of this account was thrown out.
fn phone_of(number: u8, day: u64) -> Out {
    Out {
        account: account(number),
        who: Who::Device(DeviceId::from_bytes([number; 16])),
        entry: Some(12),
        day: at(day),
    }
}

fn list_of(outs: &[Out]) -> Journal {
    let mut all = Journal::default();
    for line in outs {
        all.add_out(*line);
    }
    all
}

/// The leader has written this list into the copy of its group, with the file of the day.
pub(in crate::s3d) async fn has_list(dav: &DavClient, all: &Journal, day: u64) {
    keep(&Told::default(), dav, all, None, day).await.unwrap();
}

fn files_in(dav: &Shared) -> Vec<String> {
    let dav = dav.lock().unwrap();
    let names = dav.files.keys().filter(|name| name.contains(DIR));
    names.cloned().collect()
}

/// A copy with one group in it, and the client of its server.
struct Copy {
    root: DavClient,
    group: GroupDir,
    dav: Shared,
}

impl Copy {
    async fn new() -> Copy {
        let (url, dav) = dav_server().await;
        Copy {
            root: beside(&url, Some(KEY), 0),
            group: GroupDir::named(1, "0a1b2c3d4e5f6071"),
            dav,
        }
    }

    async fn keeps(&self, all: &Journal, through: Option<u64>, today: u64) -> Result<u64, String> {
        let dav = self.root.at(&self.group.dir);
        keep(&Told::default(), &dav, all, through, today).await
    }

    async fn reads(&self) -> Result<Beside, String> {
        let groups = [GroupDir::legacy(), self.group.clone()];
        read(&self.root, &groups, &self.group, noon(SNAPSHOT)).await
    }
}

/// RED when a restore misses somebody who was thrown out after the snapshot, or takes the lines of last year for news.
#[tokio::test]
async fn whoever_was_thrown_out_since_the_snapshot_is_in_the_list() {
    let copy = Copy::new().await;
    let old = phone_of(1, SNAPSHOT - 300);
    let new = [phone_of(2, SNAPSHOT), phone_of(3, SNAPSHOT + 1)];
    let mut all = list_of(&new);
    all.add_out(old);
    all.add_line(Erased {
        account: account(9),
        paper: EntitlementVersion(4),
        day: at(SNAPSHOT),
    });
    copy.keeps(&all, None, SNAPSHOT).await.unwrap();
    copy.keeps(&all, Some(SNAPSHOT), SNAPSHOT + 1)
        .await
        .unwrap();

    let read = copy.reads().await.unwrap().lines;
    assert_eq!(read.outs().copied().collect::<Vec<_>>(), new);
    assert_eq!(read.lines().count(), 1);
    // the old line lies there too: an older snapshot can be the one that is taken
    let folder = folder(SNAPSHOT - 300);
    assert!(files_in(&copy.dav)
        .iter()
        .any(|name| name.contains(&folder)));
}

/// RED when two servers write two files for the same lines, or when a name says who was thrown out.
#[tokio::test]
async fn the_same_lines_are_one_file_and_its_name_says_nothing() {
    let copy = Copy::new().await;
    let all = list_of(&[phone_of(2, SNAPSHOT)]);
    copy.keeps(&all, None, SNAPSHOT).await.unwrap();
    let before = files_in(&copy.dav);
    assert_eq!(before.len(), 2, "the line, and the file of the day");
    copy.keeps(&all, None, SNAPSHOT).await.unwrap();
    assert_eq!(files_in(&copy.dav), before);
    let of_the_account = "02020202";
    assert!(!before.iter().any(|name| name.contains(of_the_account)));
    // and the provider reads no account in the bytes either
    let dav = copy.dav.lock().unwrap();
    for name in &before {
        let bytes = &dav.files[name];
        assert!(!bytes.windows(16).any(|part| part == [2; 16]), "{name}");
    }
}

/// RED when a storage comes back although nobody can say who was thrown out: the file of the day is not there, and the folder can be lost. RED too
/// when the operator does not hear how far the list goes.
#[tokio::test]
async fn without_the_list_the_storage_does_not_come_back() {
    let copy = Copy::new().await;
    assert!(copy.reads().await.unwrap_err().contains(DIR));
    let all = list_of(&[phone_of(2, SNAPSHOT)]);
    copy.keeps(&all, None, SNAPSHOT + 1).await.unwrap();
    let why = copy.reads().await.unwrap_err();
    assert!(why.contains(DIR), "a later day says nothing about this one");
    copy.keeps(&all, None, SNAPSHOT).await.unwrap();
    let read = copy.reads().await.unwrap();
    assert_eq!((read.lines, read.through), (all, SNAPSHOT + 1));
}

/// RED when a damaged file is passed over. Its line is the stolen phone.
#[tokio::test]
async fn a_damaged_file_stops_the_restore() {
    let copy = Copy::new().await;
    let all = list_of(&[phone_of(2, SNAPSHOT)]);
    copy.keeps(&all, None, SNAPSHOT).await.unwrap();
    let (opened, _) = opened(SNAPSHOT);
    let line = files_in(&copy.dav);
    let line = line.iter().find(|name| !name.ends_with(&opened)).unwrap();
    {
        let mut dav = copy.dav.lock().unwrap();
        let bytes = dav.files.get_mut(line).unwrap();
        let last = bytes.last_mut().unwrap();
        *last ^= 1;
    }
    let why = copy.reads().await.unwrap_err();
    assert!(why.contains(END), "{why}");
}

/// The copy of today has two groups: the one of the servers that burnt last year, and the one that came back then. RED when a restore reads the list
/// of one of them only.
#[tokio::test]
async fn the_lists_of_all_groups_count_together() {
    let copy = Copy::new().await;
    let [old, new] = [phone_of(2, SNAPSHOT), phone_of(3, SNAPSHOT)];
    copy.keeps(&list_of(&[old]), None, SNAPSHOT).await.unwrap();
    let second = GroupDir::named(2, "7f6e5d4c3b2a1908");
    let dav = copy.root.at(&second.dir);
    let told = Told::default();
    keep(&told, &dav, &list_of(&[new]), None, SNAPSHOT)
        .await
        .unwrap();
    let groups = [copy.group.clone(), second];
    for of in &groups {
        let all = read(&copy.root, &groups, of, noon(SNAPSHOT)).await;
        assert_eq!(all.unwrap().lines, list_of(&[old, new]));
    }
}

/// RED when the program that has the login of the target lets a line go: whoever took over the store would bring a stolen phone back with the next
/// restore. And RED when the same line twice is an error, or counts as a file that left the copy.
#[tokio::test]
async fn a_line_never_goes() {
    let copy = Copy::new().await;
    let all = list_of(&[phone_of(2, SNAPSHOT)]);
    copy.keeps(&all, None, SNAPSHOT).await.unwrap();
    let dav = copy.root.at(&copy.group.dir);
    let files = files(&all, 0);
    let (path, bytes) = &files[0];
    assert!(dav.delete(path).await.is_err());
    // no file may leave this copy at all, and the second writing is fine
    dav.put_meta(path, bytes).await.unwrap();
    assert_eq!(copy.reads().await.unwrap().lines, all);
    let parts = files_in(&copy.dav);
    assert!(parts.iter().all(|name| name.ends_with(END)), "{parts:?}");
}

/// RED when the leader says "all lines are there" for a day on which the provider did not answer: the next round would not write them any more.
#[tokio::test]
async fn a_provider_that_does_not_answer_ends_no_day() {
    let copy = Copy::new().await;
    let all = list_of(&[phone_of(2, SNAPSHOT)]);
    copy.dav.lock().unwrap().refuse = Some(503);
    assert!(copy.keeps(&all, None, SNAPSHOT).await.is_err());
    copy.dav.lock().unwrap().refuse = None;
    assert!(files_in(&copy.dav).is_empty());
}

#[test]
fn the_name_of_a_list_changes_with_every_line() {
    let one = list_of(&[phone_of(2, SNAPSHOT)]);
    let two = list_of(&[phone_of(2, SNAPSHOT), phone_of(3, SNAPSHOT)]);
    assert_eq!(name_of(&one).len(), 64);
    assert_ne!(name_of(&one), name_of(&two));
    assert_eq!(name_of(&two), name_of(&two.clone()));
}

#[test]
fn a_look_is_due_at_the_start_and_every_ten_minutes() {
    let told = Told::default();
    let now = std::time::Instant::now();
    assert!(told.is_due(now));
    told.looked_at(now);
    assert!(!told.is_due(now + std::time::Duration::from_secs(599)));
    assert!(told.is_due(now + std::time::Duration::from_secs(600)));
}
