//! Two signed maps have the number 2. Until the root key says which one counts, no step of azctl builds on the map.

use azlin_proto::args;
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{ClusterMap, Disk, DiskState, ServerState};
use azlin_proto::placement::mark::{MapEpoch, MapMark};
use azlin_proto::placement::names::MapHash;
use azlin_proto::placement::sign::{accept_over, map_hash, Dispute, MapMemory, MapRow};
use azlin_proto::server_word::HeldMap;

use azinit::util::now;

use super::super::super::control::Ctl;
use super::super::super::map_tests::with_a_published_epoch;
use super::super::super::out::{self, Action};
use super::super::super::seen::Seen;
use super::super::super::words::tests::says;
use super::super::{self as map, map_key, own_trust, Answers, Root};
use super::{clocks_apart, short};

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
    two_changed_sides(ctl, first, |_| {}, change).await
}

/// [`two_sides`] where `change_ours` also changes the map that was signed on this computer.
async fn two_changed_sides(
    ctl: &Ctl,
    first: &ClusterMap,
    change_ours: impl FnOnce(&mut ClusterMap),
    change: impl FnOnce(&mut ClusterMap),
) -> TwoSides {
    let key = map_key("trial").expect("a map key");
    let mut ours = first.successor(now() - DAY);
    ours.operator = "Ours".into();
    change_ours(&mut ours);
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
    let rows = map::rows::newest(ctl, "eu1").await.unwrap();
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

/// Server `server` reports that it holds a map with the number `epoch`, which nobody here has seen.
async fn heartbeat(ctl: &Ctl, server: u64, epoch: u64) {
    let number = MapEpoch::new(epoch).unwrap();
    let mark = MapMark::new(number, MapHash::from_bytes([5; 48])).unwrap();
    says(ctl, server, |facts| facts.map = HeldMap::Map(mark)).await;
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

/// A server saw 2 and then 2' in its place. The old row is back since, and this computer never saw 2'. RED when the command refuses because it
/// knows of no dispute: then nobody can end it, and the servers never save again. RED too when it does not say so, when the person may
/// go back to an older map this way, or when a second run does not get above a server with a higher number.
#[test]
fn a_dispute_that_only_a_server_knows_is_settled_too() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let key = map_key("trial").expect("a map key");
        let mut ours = first.successor(now() - DAY);
        ours.operator = "Ours".into();
        map::publish(&ctl, &key.sign(&ours).unwrap()).await.unwrap();
        let mut theirs = ours.clone();
        theirs.operator = "Theirs".into();
        let sides = TwoSides { ours, theirs };

        let counts = hash(&sides.ours);
        let older = hash(&first);
        for answers in [Answers::default(), yes(&older)] {
            let e = settle(&ctl, answers).await.expect_err("not the newest map");
            assert!(format!("{e:#}").contains(&short(&map_hash(&sides.ours))));
            assert_eq!(newest_row(&ctl).await.epoch, 2);
        }
        let a = settle(&ctl, yes(&counts)).await.unwrap();
        assert_eq!(a.result["epoch"], 3);
        let said = |what: &str| a.warnings.iter().any(|w| w.contains(what));
        assert!(said("no two maps"), "{:?}", a.warnings);
        assert!(!said("nothing is lost"), "{:?}", a.warnings);
        for held in [&first, &sides.ours, &sides.theirs] {
            assert!(takes(&ctl, held, &sides).await, "{}", held.operator);
        }
        // server 7 took 5, which was built on 2'
        heartbeat(&ctl, 7, 5).await;
        let third = hash(&newest(&ctl).await);
        let a = settle(&ctl, yes(&third)).await.unwrap();
        assert_eq!(a.result["epoch"], 6);
        assert!(takes(&ctl, &sides.theirs, &sides).await);
    });
}

/// The command was cut off after it had kept its map on this computer and before it published it. RED when the next run takes the copy for a
/// dispute that is settled: no server has that map.
#[test]
fn a_run_that_was_cut_off_before_it_published_is_made_again() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let sides = two_sides(&ctl, &first, |_| {}).await;
        let next = sides.ours.successor(now());
        let row = map_key("trial").unwrap().sign(&next).unwrap();
        let counts = [(2, map_hash(&sides.ours))].into();
        let kept = fixture::root().settle(&row, counts).unwrap();
        map::keep_record("trial", &kept).unwrap();

        let a = settle(&ctl, yes(&hash(&sides.ours))).await.unwrap();
        assert_eq!(newest_row(&ctl).await.epoch, 4);
        assert_eq!(a.result["epoch"], 4);
        for held in [&first, &sides.ours, &sides.theirs] {
            assert!(takes(&ctl, held, &sides).await, "{}", held.operator);
        }
    });
}

/// RED when somebody with another root key hears that no two maps have one number.
#[test]
fn a_root_key_of_another_cluster_is_named_as_such() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("another computer");
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let sides = two_sides(&ctl, &first, |_| {}).await;
        let counts = hash(&sides.theirs);
        // a computer without a map key
        let io = crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_CONFIG_DIR", other.join("config"))
            .with_var("AZLIN_KEYCHAIN", "file")
            .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
            .with_var("AZLIN_DEV_STATE", &other);
        let (_run, _entered) = crate::ctx::begin(io);
        for (root, said) in [
            (fixture::root_of(2), "not the root key of the cluster"),
            (fixture::root(), "--new-key"),
        ] {
            let done = map::settle(&ctl, "trial", "eu1", Root::Open(&root), yes(&counts)).await;
            let why = format!("{:#}", done.expect_err("no map key here"));
            assert!(why.contains(said), "{why}");
        }
        assert_eq!(newest_row(&ctl).await.hash, hash(&sides.theirs));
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
/// RED when a disk is no longer listed: then no server of that side takes the new map, and the dispute never ends. RED too when the person
/// hears that nothing is lost: a piece of some files lies on disk 99, and one that lacks two others already cannot be read.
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
        let said = |what: &str| a.warnings.iter().any(|w| w.contains(what));
        for what in ["disk 98", "disk 99", "repair has nothing left to do"] {
            assert!(said(what), "{what}: {:?}", a.warnings);
        }
        assert!(!said("nothing is lost"), "{:?}", a.warnings);
    });
}

/// Two servers joined on the other side with three disks each, and files were saved there. RED when that side is given up without a word
/// about them: no server reads these disks any more, and a file with more than two pieces on them is lost. RED too when the other
/// side cannot be named instead, or when the person cannot decide to go on.
#[test]
fn files_become_unreadable_only_when_the_person_says_so() {
    for lose_files in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        with_a_published_epoch(dir.path(), |ctl, first| async move {
            let sides = two_sides(&ctl, &first, |theirs| {
                let dc = theirs.servers[0].dc;
                for (server, disks) in [(8, 81..=83), (9, 91..=93)] {
                    map::put_server(theirs, fixture::server(server, dc)).unwrap();
                    let disks = disks.map(|disk| fixture::disk(disk, server));
                    theirs.disks.extend(disks);
                }
            })
            .await;
            let counts = hash(&sides.ours);
            let refused = settle(&ctl, yes(&counts))
                .await
                .expect_err("files are lost");
            let why = format!("{refused:#}");
            for said in ["81", "93", "--counts", "--lose-files"] {
                assert!(why.contains(said), "{why}");
            }
            assert_eq!(newest_row(&ctl).await.hash, hash(&sides.theirs));

            let theirs = hash(&sides.theirs);
            let answers = Answers {
                lose_files,
                ..yes(if lose_files { &counts } else { &theirs })
            };
            let a = settle(&ctl, answers).await.unwrap();
            let nothing_lost = a.warnings.iter().any(|w| w == "nothing is lost");
            assert_eq!(nothing_lost, !lose_files, "{:?}", a.warnings);
            assert!(takes(&ctl, &sides.theirs, &sides).await);
            let map = newest(&ctl).await;
            for server in [8, 9] {
                let left = state_of(&map, server) == ServerState::Removed;
                assert_eq!(left, lose_files, "server {server}");
            }
        });
    }
}

fn state_of(map: &ClusterMap, server: u32) -> ServerState {
    map.server(server).expect("a server of the map").state
}

/// Both operators gave the number 98 to a new disk of server 7, and they are two disks. RED when nobody hears that only one of them is
/// used, when the wrong one is, or when a server of either side does not take the new map.
#[test]
fn two_disks_with_one_number_are_told_apart() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let sides = two_changed_sides(
            &ctl,
            &first,
            |ours| ours.disks.push(fixture::disk(98, 7)),
            |theirs| {
                theirs.disks.push(Disk {
                    tag: "another".into(),
                    ..fixture::disk(98, 7)
                });
            },
        )
        .await;
        let a = settle(&ctl, yes(&hash(&sides.ours))).await.unwrap();
        let said = a.warnings.iter().any(|w| w.contains("disk 98 is another"));
        assert!(said, "{:?}", a.warnings);
        let map = newest(&ctl).await;
        let disk = map.disk(98).expect("it is listed");
        assert_eq!((disk.tag.as_str(), disk.state), ("t98", DiskState::In));
        for held in [&first, &sides.ours, &sides.theirs] {
            assert!(takes(&ctl, held, &sides).await, "{}", held.operator);
        }
    });
}

/// RED when a wrong clock is not said, in either direction, or when a minute already is.
#[test]
fn a_wrong_clock_is_said() {
    let now = 1_760_000_000;
    assert_eq!(clocks_apart(now, now + 60), None);
    for (here, said) in [(now + DAY, "ahead of"), (now - DAY, "behind")] {
        let says = clocks_apart(here, now).expect("a day");
        assert!(says.contains(said), "{says}");
    }
}
