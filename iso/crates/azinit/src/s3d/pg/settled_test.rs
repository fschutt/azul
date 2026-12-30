//! When a server may say that everything is at home, and so go down for its update: not while a shard lies where no list
//! of its group looks for it.

use std::collections::BTreeSet;

use azlin_proto::outcome::Read;
use azlin_proto::placement::map::{Disk, DiskState, Server};
use azlin_proto::placement::DiskId;
use azlin_proto::receipt::Receipt;
use azlin_proto::units::UnixSecs;
use futures::future::BoxFuture;

use super::check::Catalog;
use super::plan::View;
use super::tests::{chunk, put_on, sibling, write, written_around, Chunk, Stage0};
use super::unsaved::Freshness;
use super::PassReport;
use crate::s3d::upgrade::placed_gate;

/// Later than any shard the tests write, so none counts as young.
const NOW: i64 = 4_000_000_000;

/// What the server's own gate says about going down now. It is not the only server.
fn may_go_down(s: &Stage0) -> Result<(), String> {
    let health = s.engine.health();
    placed_gate(&health, s.map.epoch, false, UnixSecs::new(NOW))
}

/// A chunk and a disk that none of the lists of its group names.
fn with_an_odd_disk(s: &Stage0) -> (Chunk, DiskId) {
    let now = UnixSecs::new(NOW);
    let view = View::build(s.map.clone(), 1, &[], now, &[], &BTreeSet::new());
    for n in 0..100_000 {
        let c = chunk(n);
        let holders = view.holders(c.pg);
        if let Some(odd) = (1..=12).find(|disk| !holders.contains(disk)) {
            return (c, odd);
        }
    }
    panic!("setup: the lists of every group name all disks");
}

/// Writes the positions `odd` of `c` to `disk`, and the others to their homes.
async fn write_oddly(s: &Stage0, c: &Chunk, odd: &[u8], disk: DiskId) {
    write(s, c, odd).await;
    for pos in odd {
        put_on(s, c, *pos, disk, &c.shards[usize::from(*pos)]).await;
    }
}

/// Three shards are at home and three where nobody looks, so the pass counts the chunk as lost. It must still count as
/// work: the update waits. RED when a chunk that counts as lost drops out of what the gate reads.
#[tokio::test]
async fn a_chunk_that_is_called_lost_by_mistake_holds_the_update_until_it_is_at_home() {
    let s = Stage0::new();
    let (c, disk) = with_an_odd_disk(&s);
    write_oddly(&s, &c, &[3, 4, 5], disk).await;

    s.pass(NOW).await;
    let health = s.engine.health();
    assert_eq!(health.lost_chunks, 1, "setup: the lists see three");
    assert_eq!(health.histogram.below(6), 1);
    assert!(!health.settled);
    assert!(may_go_down(&s).is_err());

    // that pass brought the three home
    s.pass(NOW).await;
    assert_eq!(s.engine.health().lost_chunks, 0);
    assert_eq!(may_go_down(&s), Ok(()));
}

/// All six lie where nobody looks, so every list of the group is empty and no group needs work, and they cannot go home
/// yet. RED when a pass counts as "settled" because its groups need no work. As soon as they are at home the update goes
/// on, in the same pass. iso/mutants/SETTLED-STRAYS.patch brings the fault back.
#[tokio::test]
async fn shards_that_no_list_names_hold_the_update_until_they_are_at_home() {
    let s = Stage0::new();
    let (c, disk) = with_an_odd_disk(&s);
    write_oddly(&s, &c, &[0, 1, 2, 3, 4, 5], disk).await;
    s.engine
        .set_catalog(std::sync::Arc::new(Metadata::CannotBeRead));
    let report = s.pass(NOW).await;
    assert!(report.tasks.is_empty(), "setup: {:?}", report.tasks);
    assert!(may_go_down(&s).is_err());

    s.engine
        .set_catalog(std::sync::Arc::new(Metadata::NamesAll));
    let report = s.pass(NOW).await;
    let copied: u64 = report.pushed.iter().map(|(_, p)| p.copied).sum();
    assert_eq!(copied, 6);
    assert_eq!(may_go_down(&s), Ok(()));
}

/// The same while the operator has paused the repair: nobody looks at the disks, so nobody can say it. RED when a
/// paused server without work of its own says "settled".
#[tokio::test]
async fn a_paused_repair_holds_the_update_and_says_so() {
    let s = Stage0::new();
    let (c, disk) = with_an_odd_disk(&s);
    write_oddly(&s, &c, &[0, 1, 2, 3, 4, 5], disk).await;
    s.engine.pause(NOW + 3600);
    s.pass(NOW).await;
    let why = may_go_down(&s).unwrap_err();
    assert!(why.contains("paused"), "{why}");

    s.engine.resume();
    s.pass(NOW).await;
    s.pass(NOW).await;
    assert_eq!(may_go_down(&s), Ok(()));
}

/// Metadata that says the same of every chunk.
#[derive(Debug, Clone, Copy)]
enum Metadata {
    NamesAll,
    /// No saved file has it.
    NamesNone,
    /// The same, but this server has just started, and the newest commits may be missing in its copy.
    NamesNoneAndMayBeBehind,
    CannotBeRead,
}

impl Catalog for Metadata {
    fn chunk(&self, _chunk: &[u8; 16]) -> BoxFuture<'_, Read<(u32, [u8; 32])>> {
        let answer = match self {
            Metadata::NamesAll => Read::Found((0, [0; 32])),
            Metadata::NamesNone | Metadata::NamesNoneAndMayBeBehind => Read::Absent,
            Metadata::CannotBeRead => Read::Failed("the file is damaged".into()),
        };
        Box::pin(std::future::ready(answer))
    }

    fn receipts(&self, _chunk: &[u8; 16]) -> BoxFuture<'_, Read<Vec<Receipt>>> {
        Box::pin(std::future::ready(Read::Absent))
    }

    fn freshness(&self) -> BoxFuture<'_, Freshness> {
        Box::pin(std::future::ready(match self {
            Metadata::NamesNoneAndMayBeBehind => Freshness::MayBeBehind,
            Metadata::NamesAll | Metadata::NamesNone | Metadata::CannotBeRead => {
                Freshness::UpToDate
            }
        }))
    }
}

/// What is wrong with a chunk of a group that this server looks after.
#[derive(Debug, Clone, Copy)]
enum Wrong {
    /// Five shards are at home, and nobody has the sixth.
    OneMissing,
    /// One shard lies on the first substitute, which the lists of the group name.
    OnSubstitute,
}

/// Every case of [`Wrong`], once with the chunk alone in its group and once beside a whole one, looked at with
/// `metadata` for the first time.
async fn each_case(metadata: Metadata) -> Vec<(String, Stage0, PassReport)> {
    let mut out = Vec::new();
    for wrong in [Wrong::OneMissing, Wrong::OnSubstitute] {
        for beside in 0..2 {
            let s = Stage0::new();
            let c = chunk(6);
            match wrong {
                Wrong::OneMissing => write(&s, &c, &[5]).await,
                Wrong::OnSubstitute => {
                    written_around(&s, &c).await;
                }
            }
            for n in 0..beside {
                write(&s, &sibling(&c, 1_000 + n), &[]).await;
            }
            s.engine.set_catalog(std::sync::Arc::new(metadata));
            let report = s.pass(NOW).await;
            out.push((
                format!("{metadata:?}, {wrong:?}, {beside} beside it"),
                s,
                report,
            ));
        }
    }
    out
}

/// Somebody began an upload while a server was restarting, and closed the app. The server that looks after the group
/// must get its update, and the report says how many chunks it left out. RED when such a chunk counts like a saved one:
/// the update waits for up to 7 days.
#[tokio::test]
async fn a_chunk_that_no_file_has_holds_no_update_and_is_counted_apart() {
    for (case, s, report) in each_case(Metadata::NamesNone).await {
        assert_eq!(may_go_down(&s), Ok(()), "{case}");
        let health = s.engine.health();
        assert_eq!((health.unsaved, health.lost_chunks), (1, 0), "{case}");
        let rebuilt: u64 = report.healed.iter().map(|(_, h)| h.rebuilt).sum();
        let copied: u64 = report.pushed.iter().map(|(_, p)| p.copied).sum();
        assert_eq!((rebuilt, copied), (0, 0), "{case}: nothing is written");
    }
}

/// The server's copy of the metadata may be behind, so a file that was saved a minute ago may have the chunk. RED when
/// "not in my copy" is enough to let the update go on.
#[tokio::test]
async fn a_server_that_may_be_behind_does_not_say_that_no_file_has_a_chunk() {
    for (case, s, _) in each_case(Metadata::NamesNoneAndMayBeBehind).await {
        assert!(may_go_down(&s).is_err(), "{case}");
        assert_eq!(s.engine.health().unsaved, 0, "{case}");
        s.pass(NOW).await;
        assert!(may_go_down(&s).is_err(), "{case}, the second time");
    }
}

/// RED when a chunk of a saved file, or one of which nobody can say it, is left out of the count.
#[tokio::test]
async fn a_chunk_of_a_saved_file_holds_the_update_until_it_is_whole_at_home() {
    for (case, s, _) in each_case(Metadata::NamesAll).await {
        assert!(may_go_down(&s).is_err(), "{case}");
        s.pass(NOW).await;
        assert_eq!(may_go_down(&s), Ok(()), "{case}: it is at home now");
        assert_eq!(s.engine.health().unsaved, 0, "{case}");
    }
    for (case, s, _) in each_case(Metadata::CannotBeRead).await {
        assert!(may_go_down(&s).is_err(), "{case}");
        s.pass(NOW).await;
        assert!(may_go_down(&s).is_err(), "{case}, the second time");
        assert_eq!(s.engine.health().unsaved, 0, "{case}");
    }
}

/// Somebody began an upload and closed the app. Its shards lie on a substitute for up to 7 days, and no saved file has
/// them. RED when they hold the update: one such upload a week, and the server never gets one.
#[tokio::test]
async fn an_upload_that_was_left_holds_no_update() {
    let s = Stage0::new();
    let (c, disk) = with_an_odd_disk(&s);
    write_oddly(&s, &c, &[0, 1, 2, 3, 4, 5], disk).await;
    s.engine
        .set_catalog(std::sync::Arc::new(Metadata::NamesNone));
    let report = s.pass(NOW).await;
    let (_, pushed) = report.pushed.iter().find(|(d, _)| *d == disk).unwrap();
    assert_eq!((pushed.unsaved, pushed.left, pushed.copied), (6, 0, 0));
    assert_eq!(may_go_down(&s), Ok(()));

    // a copy that may be behind does not prove that no file has them
    s.engine
        .set_catalog(std::sync::Arc::new(Metadata::NamesNoneAndMayBeBehind));
    s.pass(NOW).await;
    assert!(may_go_down(&s).is_err());
}

/// The metadata cannot be read, so nobody knows whether a saved file has the shards. RED when that counts as "no file",
/// or when it is forgotten after a few looks.
#[tokio::test]
async fn shards_hold_the_update_as_long_as_the_metadata_cannot_be_read() {
    let s = Stage0::new();
    let (c, disk) = with_an_odd_disk(&s);
    write_oddly(&s, &c, &[0, 1, 2, 3, 4, 5], disk).await;
    s.engine
        .set_catalog(std::sync::Arc::new(Metadata::CannotBeRead));
    for _ in 0..3 {
        let report = s.pass(NOW).await;
        let (_, pushed) = report.pushed.iter().find(|(d, _)| *d == disk).unwrap();
        assert_eq!((pushed.unsaved, pushed.left, pushed.copied), (0, 6, 0));
        assert!(may_go_down(&s).is_err());
    }
}

/// The groups are another server's, and it does not take the shards back now. RED when a server that has no group to
/// work on says "settled" with such shards on its disks.
#[tokio::test]
async fn shards_of_another_server_hold_the_update_as_long_as_they_do_not_go_home() {
    let mut s = Stage0::new();
    let c = chunk(1);
    write(&s, &c, &[]).await;
    let mut map = (*s.map).clone();
    for disk in &mut map.disks {
        disk.state = DiskState::Draining;
    }
    let first = map.servers[0].clone();
    map.servers.push(Server {
        id: 2,
        name: "s2".into(),
        ..first
    });
    map.disks.extend((13..=24).map(|id| Disk {
        id,
        server: 2,
        tag: format!("t{id}"),
        capacity_gb: 16_000,
        state: DiskState::In,
        weight_milli: 1000,
    }));
    s.map = std::sync::Arc::new(map);

    let report = s.pass(NOW).await;
    assert!(report.groups.is_empty(), "setup: no group is its own");
    let left: u64 = report.pushed.iter().map(|(_, p)| p.left).sum();
    assert_eq!(left, 6, "setup: server 2 does not answer");
    assert!(may_go_down(&s).is_err());
}
