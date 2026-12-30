//! Two signed maps have the number 2. Until the root key says which one counts, no step of azctl builds on the map.

use azlin_proto::args;
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{ClusterMap, Disk, DiskState, ServerState};
use azlin_proto::placement::sign::{accept_over, map_hash, Dispute, MapMemory, MapRow};

use azinit::util::now;

use super::super::super::control::Ctl;
use super::super::super::map_tests::with_a_published_epoch;
use super::super::super::out::{self, Action};
use super::super::super::seen::Seen;
use super::super::{self as map, map_key, own_trust, Answers, Root};
use super::{clocks_agree, short, since, Known};

const DAY: i64 = 86_400;

/// Two maps on top of `first`, both under the same key.
struct TwoSides {
    /// Signed on this computer; its row is no longer in the database.
    ours: ClusterMap,
    /// The one that took its row.
    theirs: ClusterMap,
}

/// This computer has taken map 2. Then somebody puts another map 2 into its row, which is `first` with what `change` does to it.
async fn two_sides(
    ctl: &Ctl,
    first: &ClusterMap,
    change: impl FnOnce(&mut ClusterMap),
) -> TwoSides {
    let key = map_key("trial").expect("a map key");
    let mut ours = first.successor(now() - DAY);
    ours.operator = "Ours".into();
    map::publish(ctl, &key.sign(&ours).unwrap()).await.unwrap();
    assert_eq!(newest(ctl).await.operator, "Ours");

    let mut theirs = first.successor(now() - DAY);
    theirs.operator = "Theirs".into();
    change(&mut theirs);
    delete(ctl, 2).await;
    map::publish(ctl, &key.sign(&theirs).unwrap())
        .await
        .unwrap();
    TwoSides { ours, theirs }
}

async fn newest(ctl: &Ctl) -> ClusterMap {
    let published = map::published(ctl, "trial", "eu1").await.unwrap();
    published.expect("a map").1
}

async fn delete(ctl: &Ctl, epoch: u64) {
    let sql = "delete from cluster_maps where epoch = ?";
    ctl.client.execute(sql, args![epoch]).await.unwrap();
}

/// The newest row of the database, whatever azctl thinks of it.
async fn newest_row(ctl: &Ctl) -> MapRow {
    let rows = map::newest_rows(ctl, "eu1", 1).await.unwrap();
    rows.into_iter().next().expect("a row")
}

async fn settle(ctl: &Ctl, answers: Answers<'_>) -> anyhow::Result<Action> {
    map::settle(ctl, "trial", "eu1", Root::Open(&fixture::root()), answers).await
}

fn hash(map: &ClusterMap) -> String {
    map_hash(map).to_string()
}

/// `--counts HASH --yes`
fn yes(counts: &str) -> Answers<'_> {
    Answers {
        counts: Some(counts),
        yes: true,
        ..Answers::default()
    }
}

async fn heartbeat(ctl: &Ctl, server: i64, epoch: u64) {
    ctl.client
        .execute(
            "insert or replace into node_status (node_id, received_at, reported_at, map_epoch) values (?, ?, ?, ?)",
            args![server, now(), now(), epoch],
        )
        .await
        .unwrap();
}

/// Whether a server that holds `held` and knows of the dispute takes the newest row.
async fn takes(ctl: &Ctl, held: &ClusterMap, sides: &TwoSides) -> bool {
    let key = map_key("trial").expect("a map key");
    let row = newest_row(ctl).await;
    let memory = MapMemory {
        dispute: Some(Dispute {
            epoch: 2,
            since: now(),
            hashes: [map_hash(&sides.ours), map_hash(&sides.theirs)].into(),
        }),
        ..MapMemory::of(&key.sign(held).unwrap(), held)
    };
    let trust = own_trust(ctl, "trial").await.unwrap();
    let rows = std::slice::from_ref(&row);
    let look = accept_over(&trust, Some(&memory), Some(held), "eu1", rows, now());
    look.take.is_some_and(|(taken, _)| taken == row)
}

/// The owner's rule: the word of the root key ends a dispute, and a new map key is only offered with it. RED when the word needs one,
/// when a server on either side does not take the new map, or when azctl still refuses changes afterwards.
#[test]
fn the_order_is_good_without_a_new_map_key() {
    for ours_counts in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        with_a_published_epoch(dir.path(), |ctl, first| async move {
            let sides = two_sides(&ctl, &first, |_| {}).await;
            let counting = if ours_counts {
                &sides.ours
            } else {
                &sides.theirs
            };
            let a = settle(&ctl, yes(&hash(counting))).await.unwrap();
            assert_eq!(a.result["epoch"], 3);
            assert_eq!(a.result["key_gen"], 0);
            assert_eq!(a.result["new_key"], false);
            assert!(
                a.warnings.iter().any(|w| w.contains("map key rotate")),
                "nobody said that the key may be stolen: {:?}",
                a.warnings
            );
            for held in [&first, &sides.ours, &sides.theirs] {
                assert!(
                    takes(&ctl, held, &sides).await,
                    "a server with {}",
                    held.operator
                );
            }
            let map = newest(&ctl).await;
            assert_eq!((map.epoch, &map.operator), (3, &counting.operator));
            map::draft(&ctl, "trial", "eu1").await.expect("a draft");
        });
    }
}

/// RED when a step builds on one of two maps with one number, or when putting the old row back ends the dispute.
#[test]
fn no_step_builds_on_the_map_while_a_dispute_is_open() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let sides = two_sides(&ctl, &first, |_| {}).await;
        for put_back in [false, true] {
            if put_back {
                delete(&ctl, 2).await;
                let key = map_key("trial").unwrap();
                map::publish(&ctl, &key.sign(&sides.ours).unwrap())
                    .await
                    .unwrap();
            }
            let draft = map::draft(&ctl, "trial", "eu1").await.map(|_| ());
            let apply = map::apply(&ctl, "trial", "eu1", 1, true, false, false, None).await;
            for refused in [draft, apply.map(|_| ())] {
                let e = refused.expect_err("two maps have the number 2");
                assert_eq!(out::kind_of(&e), out::REFUSED);
                let why = format!("{e:#}");
                assert!(why.contains(map::keys::SETTLE), "{why}");
                assert!(why.contains("voter"), "{why}");
            }
            assert_eq!(newest_row(&ctl).await.epoch, 2);
        }
    });
}

/// This computer holds 3, the database was set back to 1, and somebody signed a new 2 there. RED when our 3 is put on top of it: then
/// every server finds a map that is built on another 2.
#[test]
fn a_lost_map_is_not_put_on_top_of_another_one() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let key = map_key("trial").unwrap();
        let sides = two_sides(&ctl, &first, |_| {}).await;
        // the dispute is not known here yet: this computer took 2 and 3 before
        let third = sides.ours.successor(now());
        let fourth = third.successor(now());
        for map in [&third, &fourth] {
            let row = key.sign(map).unwrap();
            map::keep_record("trial", &row).unwrap();
            let memory = MapMemory::of(&row, map);
            ctl.seen.change(|seen| seen.map(&memory)).await.unwrap();
        }
        let e = map::apply(&ctl, "trial", "eu1", 1, true, false, false, None)
            .await
            .expect_err("another 2 is there");
        assert!(format!("{e:#}").contains(map::keys::SETTLE), "{e:#}");
        assert_eq!(newest_row(&ctl).await.hash, hash(&sides.theirs));

        let a = settle(&ctl, yes(&hash(&fourth))).await.unwrap();
        assert_eq!(a.result["epoch"], 5);
        for held in [&first, &sides.ours, &sides.theirs, &fourth] {
            assert!(
                takes(&ctl, held, &sides).await,
                "a server with {}",
                held.epoch
            );
        }
    });
}

/// RED when a hash that no map of the dispute has publishes something, or when the person does not see which maps there are.
#[test]
fn a_wrong_hash_publishes_nothing_and_shows_the_maps() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let sides = two_sides(&ctl, &first, |_| {}).await;
        let of_first = hash(&first);
        let none = Answers {
            yes: true,
            ..Answers::default()
        };
        for answers in [none, yes("0000000000000000"), yes(&of_first), yes("")] {
            let e = settle(&ctl, answers).await.expect_err("no map of the two");
            assert_eq!(out::kind_of(&e), out::REFUSED);
            let why = format!("{e:#}");
            for side in [&sides.ours, &sides.theirs] {
                assert!(why.contains(&short(&map_hash(side))), "{why}");
                assert!(why.contains(&side.operator), "{why}");
            }
            assert_eq!(newest_row(&ctl).await.epoch, 2);
        }
    });
}

#[test]
fn without_a_dispute_there_is_nothing_to_settle() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let e = settle(&ctl, yes(&hash(&first))).await.expect_err("one map");
        assert!(format!("{e:#}").contains("no two maps"), "{e:#}");
        assert_eq!(newest_row(&ctl).await.epoch, 1);
    });
}

/// Server 7 holds map 5, which this computer never saw. RED when the new map gets a number that this server does not take, or when a
/// server can push the numbers up as far as it likes.
#[test]
fn the_new_number_is_above_what_the_servers_hold() {
    for (says, number) in [(5, 6), (9_000_000_000_000, 3)] {
        let dir = tempfile::tempdir().unwrap();
        with_a_published_epoch(dir.path(), |ctl, first| async move {
            let sides = two_sides(&ctl, &first, |_| {}).await;
            heartbeat(&ctl, 7, says).await;
            let a = settle(&ctl, yes(&hash(&sides.ours))).await.unwrap();
            assert_eq!(a.result["epoch"], number);
            assert_eq!(newest_row(&ctl).await.epoch, number);
            let doubted = a
                .warnings
                .iter()
                .any(|w| w.contains("no operator signs that many"));
            assert_eq!(doubted, says > 5, "{:?}", a.warnings);
        });
    }
}

/// The person at the terminal: the first question is about the map, the second about the key. RED when a no to the second one stops the
/// word of the root key, when a yes does not replace the key, or when a no to the first one publishes something.
#[test]
fn a_person_may_say_no_to_the_new_map_key() {
    for (answers, number, gen) in [("n\n", 2, 0), ("y\nn\n", 3, 0), ("y\ny\n", 3, 1)] {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().to_path_buf();
        with_a_published_epoch(dir.path(), |ctl, first| async move {
            let sides = two_sides(&ctl, &first, |_| {}).await;
            let done = {
                let io = crate::Io::new(std::io::sink(), std::io::sink())
                    .with_var("AZLIN_CONFIG_DIR", config.join("config"))
                    .with_var("AZLIN_KEYCHAIN", "file")
                    .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
                    .with_var("AZLIN_DEV_STATE", &config)
                    .with_stdin(std::io::Cursor::new(answers));
                let (_run, _entered) = crate::ctx::begin(io);
                let counts = hash(&sides.ours);
                let answers = Answers {
                    yes: false,
                    ..yes(&counts)
                };
                settle(&ctl, answers).await
            };
            assert_eq!(done.is_ok(), number == 3, "{answers:?}: {done:?}");
            let row = newest_row(&ctl).await;
            assert_eq!((row.epoch, row.key_gen), (number, gen), "{answers:?}");
            assert_eq!(map_key("trial").map(|key| key.gen), Some(gen));
            // the rest was signed again as well: no rotation is left half done
            assert_eq!(ctl.seen.read(Seen::rotation).unwrap(), None);
        });
    }
}

/// The plan of the command changes nothing.
#[test]
fn a_dry_run_publishes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let sides = two_sides(&ctl, &first, |_| {}).await;
        let counts = hash(&sides.ours);
        let plan = Answers {
            dry_run: true,
            new_key: true,
            ..yes(&counts)
        };
        let text = settle(&ctl, plan).await.unwrap().text();
        for said in ["writing stands still", "reading goes on", "nothing is lost"] {
            assert!(text.contains(said), "{text}");
        }
        assert_eq!(newest_row(&ctl).await.epoch, 2);
        assert_eq!(map_key("trial").map(|key| key.gen), Some(0));
    });
}

/// On the side that is given up disk 98 joined server 7, and server 9 joined with disk 99. Files were written there before the dispute.
/// RED when a disk is no longer listed: then no server of that side takes the new map, and the dispute never ends.
#[test]
fn a_disk_that_was_in_use_on_the_other_side_stays_listed() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let sides = two_sides(&ctl, &first, |theirs| {
            let dc = theirs.servers[0].dc;
            map::put_server(theirs, fixture::server(9, dc)).unwrap();
            theirs
                .disks
                .extend([fixture::disk(98, 7), fixture::disk(99, 9)]);
        })
        .await;
        let a = settle(&ctl, yes(&hash(&sides.ours))).await.unwrap();
        for held in [&first, &sides.ours, &sides.theirs] {
            assert!(
                takes(&ctl, held, &sides).await,
                "a server with {}",
                held.operator
            );
        }
        let map = newest(&ctl).await;
        let state = |id| map.disk(id).map(|disk: &Disk| disk.state);
        assert_eq!(state(98), Some(DiskState::In));
        assert_eq!(state(99), Some(DiskState::Out));
        assert_eq!(map.server(9).map(|s| s.state), Some(ServerState::Removed));
        for disk in ["disk 98", "disk 99"] {
            assert!(
                a.warnings.iter().any(|w| w.contains(disk)),
                "{:?}",
                a.warnings
            );
        }
    });
}

/// RED when the signed time begins after this computer met the dispute, before both maps were there, or at a time that a map only claims
/// to have been signed at.
#[test]
fn the_dispute_begins_when_both_maps_were_there() {
    let now = 1_760_000_000;
    let trust = azlin_proto::placement::sign::key_trust(
        Some(&fixture::root().id()),
        &[],
        &[fixture::vouched(&fixture::map_key(0), 0)],
    );
    let base = fixture::grid(
        1,
        1,
        6,
        azlin_proto::placement::Rule::ONE_SERVER,
        fixture::even,
    );
    let signed = |at: i64| {
        let row = fixture::map_key(0).sign(&base.successor(at)).unwrap();
        Known::of(&trust, "test", row).expect("a good map")
    };
    let ours = signed(now - 10 * DAY);
    let from = |theirs: i64, here: Option<i64>| {
        let held = here.map(|since| MapMemory {
            dispute: Some(Dispute {
                epoch: 2,
                since,
                hashes: Default::default(),
            }),
            ..ours.memory()
        });
        since(Some(&ours), &[&signed(theirs)], held.as_ref(), now)
    };
    assert_eq!(from(now - 5 * DAY, None), now - 5 * DAY);
    assert_eq!(from(now - 90 * DAY, None), now - 10 * DAY);
    assert_eq!(from(now + 90 * DAY, None), now - 10 * DAY);
    assert_eq!(from(now - 5 * DAY, Some(now - DAY)), now - 5 * DAY);
    assert_eq!(from(now - DAY, Some(now - 5 * DAY)), now - 5 * DAY);
}

/// RED when the root key signs times by a clock that is wrong, in either direction.
#[test]
fn a_wrong_clock_signs_nothing() {
    let now = 1_760_000_000;
    clocks_agree(now, now + 60).expect("a minute");
    for (here, said) in [(now + DAY, "ahead of"), (now - DAY, "behind")] {
        let e = clocks_agree(here, now).expect_err("a day");
        assert!(format!("{e:#}").contains(said), "{e:#}");
    }
}
