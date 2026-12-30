//! A computer that has nothing but the kit from the safe gets the next map key, and signs the map again with it.

use azlin_clusterkeys::root::{MadeFrom, NewMapKey};
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::sign::{MapKey, Uses};
use azlin_proto::server_word::HeldMap;

use azinit::util::now;

use super::super::super::config::secret_name;
use super::super::super::control::Ctl;
use super::super::super::keychain;
use super::super::super::map_tests::with_a_published_epoch;
use super::super::super::out::{self, Action};
use super::super::super::seen::Seen;
use super::super::held::tests::while_they_report;
use super::super::{self as map, NotSignedHere, OldKey, Root};
use super::take;

/// Generation `gen` as the kit gives it: no generation before it signs any more.
fn of_the_kit(gen: u32) -> NewMapKey {
    let key = fixture::map_key(gen);
    let row = fixture::root()
        .vouch(&key, Uses::ALL, gen, now())
        .expect("the word of the root");
    NewMapKey {
        key,
        row,
        from: MadeFrom::TheKit,
    }
}

/// Takes from this computer what an empty one does not have: the map key, and what azctl has seen.
async fn empty_this_computer(ctl: &Ctl) {
    keychain::delete(&secret_name("trial", "map-key")).expect("the key store of the test");
    ctl.seen
        .change(|seen| *seen = Seen::default())
        .await
        .expect("the memory of azctl");
}

async fn rotate(ctl: &Ctl, answer: NotSignedHere<'_>, dry_run: bool) -> anyhow::Result<Action> {
    let root = fixture::root();
    let rotation = map::rotate(
        ctl,
        "trial",
        Root::Open(&root),
        OldKey::SignsOneMoreDay,
        answer,
        true,
        dry_run,
    );
    while_they_report(ctl, &[7], HeldMap::None, rotation).await
}

async fn newest(ctl: &Ctl) -> (u64, u32) {
    let (row, _) = map::published(ctl, "trial", "eu1")
        .await
        .expect("the newest map counts")
        .expect("a map");
    (row.epoch, row.key_gen)
}

/// The key of the kit ends the lost one, which has signed the newest map. The empty computer reads that map all the same, shows it to the
/// person, and signs it again with the key of the kit. No other key is made.
#[test]
fn an_empty_computer_signs_the_map_again_with_the_key_of_the_kit() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first: ClusterMap| async move {
        empty_this_computer(&ctl).await;
        let new = of_the_kit(100);
        take(&ctl, "trial", &new).await.unwrap();

        assert_eq!(map::own_card("trial"), Some(new.key.card()));
        let trust = map::own_trust(&ctl, "trial").await.unwrap();
        assert!(!trust.accepts(0, now()) && trust.accepts(100, now()));
        assert_eq!(newest(&ctl).await, (first.epoch, 0));

        let plan = rotate(&ctl, NotSignedHere::Ask, true).await.unwrap();
        let read = plan.details["plan_hash"]
            .as_str()
            .expect("the hash of the plan");
        let done = rotate(&ctl, NotSignedHere::Read(read), false)
            .await
            .unwrap();
        assert_eq!(done.result["gen"], 100);
        assert_eq!(done.result["new_key"], false);
        assert_eq!(newest(&ctl).await, (first.epoch + 1, 100));
    });
}

/// The run was cut off after the row was there. The second one takes the same key, and the table has one row of it.
#[test]
fn a_run_that_was_cut_off_takes_the_same_key_again() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        empty_this_computer(&ctl).await;
        let new = of_the_kit(100);
        take(&ctl, "trial", &new).await.unwrap();
        keychain::delete(&secret_name("trial", "map-key")).unwrap();
        take(&ctl, "trial", &new).await.unwrap();
        assert_eq!(map::own_card("trial"), Some(new.key.card()));
        assert_eq!(map::key_rows(&ctl).await.unwrap().len(), 2);
    });
}

/// The computer was not empty: its own key stays in the key store beside the new one.
#[test]
fn the_key_that_was_here_before_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let before = map::map_key("trial").expect("the first map key");
        take(&ctl, "trial", &of_the_kit(100)).await.unwrap();
        match keychain::read(&secret_name("trial", "map-key-g0")) {
            keychain::Read::Found(entry) => {
                let kept = MapKey::from_entry(&entry).expect("a map key");
                assert_eq!(kept.card(), before.card());
            }
            keychain::Read::Absent => panic!("the old key is gone"),
            keychain::Read::Failed(why) => panic!("{why}"),
        }
    });
}

/// An old kit: the cluster has replaced its map key since. The number of the kit's key is taken by another key, or lies below the newest
/// one. This computer keeps the key that it has, and the table its rows.
#[test]
fn a_key_that_is_not_the_newest_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        rotate(&ctl, NotSignedHere::Ask, false).await.unwrap();
        let own = map::own_card("trial");
        for gen in [0, 1] {
            let why = take(&ctl, "trial", &of_the_kit(gen))
                .await
                .expect_err("a later key is there");
            assert_eq!(out::kind_of(&why), out::REFUSED, "{why:#}");
        }
        assert_eq!(map::own_card("trial"), own);

        empty_this_computer(&ctl).await;
        let why = take(&ctl, "trial", &of_the_kit(1))
            .await
            .expect_err("another key has this number");
        assert!(
            format!("{why:#}").contains("generation 1 or a later one"),
            "{why:#}"
        );
        assert_eq!(map::own_card("trial"), None);
        assert_eq!(map::key_rows(&ctl).await.unwrap().len(), 2);
    });
}

/// The kit of another cluster of the same operator, typed in on a computer that has a map key already.
#[test]
fn the_kit_of_another_cluster_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let root = fixture::root();
        let key = fixture::map_key_for(fixture::issuer_for(&root, "us1"), 100, 1);
        let row = root.vouch(&key, Uses::ALL, 100, now()).unwrap();
        let new = NewMapKey {
            key,
            row,
            from: MadeFrom::TheKit,
        };
        let own = map::own_card("trial");
        let why = take(&ctl, "trial", &new)
            .await
            .expect_err("another cluster");
        assert!(format!("{why:#}").contains("eu1"), "{why:#}");
        assert_eq!(map::own_card("trial"), own);
        assert_eq!(map::key_rows(&ctl).await.unwrap().len(), 1);
    });
}
