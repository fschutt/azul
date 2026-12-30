//! Nothing is signed on top of a control database that was set back, also not by a computer that knows of no newer map.

use std::future::Future;

use azlin_proto::placement::fixture;
use azlin_proto::placement::map::Rule;
use azlin_proto::placement::mark::{MapEpoch, MapMark};

use super::super::super::map_tests::with_a_published_epoch;
use super::super::super::words::tests::{key_of, pubkey_of, says, signs, with_two_servers, write};
use super::super::{apply, save_draft, Draft};
use super::*;

const T0: i64 = 1_760_000_000;
/// Two looks: for a question that nobody answers.
const SHORT: Duration = Duration::from_millis(1_100);

/// Runs `step` while each of `servers` signs a new report again and again, in which it holds `map`. A server does so every 30 seconds.
pub(crate) async fn while_they_report<T>(
    ctl: &Ctl,
    servers: &[u64],
    map: HeldMap,
    step: impl Future<Output = T>,
) -> T {
    let reports = async {
        loop {
            for server in servers {
                report(ctl, *server, map).await;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::select! {
        done = step => done,
        () = reports => unreachable!("they go on for ever"),
    }
}

/// The next report of `server`: its time is later than that of the one before.
async fn report(ctl: &Ctl, server: u64, map: HeldMap) {
    let asked = Speaker {
        server,
        sign_pubkey: pubkey_of(server),
    };
    let before = words(ctl, &[asked]).await.expect("the reports");
    let before = before.get(&server).map_or(0, |word| word.facts().said_at);
    says(ctl, server, |facts| {
        facts.said_at = facts.said_at.max(before + 1);
        facts.map = map;
    })
    .await;
}

fn mark(map: &ClusterMap) -> MapMark {
    let number = MapEpoch::new(map.epoch).expect("a number");
    MapMark::new(number, map_hash(map)).expect("a hash")
}

/// Map 2 was signed on another computer, and the servers took it. Then the control database is set back to the day of map 1, with the
/// reports of that day. RED when this computer signs a second map 2 on top of map 1: only the root key ends that.
#[test]
fn a_computer_that_never_saw_the_newer_map_signs_nothing_on_a_restored_one() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        says(&ctl, 7, |facts| facts.map = HeldMap::Map(mark(&first))).await;
        let mut draft = Draft::on(&first, T0);
        draft.map.operator = "Nord".into();
        save_draft("trial", &draft).unwrap();
        let sign = || apply(&ctl, "trial", "eu1", 1, true, false, false, None);
        let numbers = || async {
            let rows = ctl.rows("select epoch from cluster_maps order by epoch", vec![]);
            let rows = rows.await.unwrap();
            rows.iter()
                .map(|row| row["epoch"].clone())
                .collect::<Vec<_>>()
        };

        let second = HeldMap::Map(mark(&first.successor(T0)));
        // the first report after the question, when the draft and the reports of that day have been read
        let later = async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            while_they_report(&ctl, &[7], second, std::future::pending::<()>()).await;
        };
        let e = tokio::select! {
            signed = sign() => signed,
            () = later => unreachable!("they go on for ever"),
        };
        let e = format!("{:#}", e.expect_err("server 7 holds map 2"));
        assert!(e.contains("server 7 says that it holds map epoch 2"), "{e}");
        assert_eq!(numbers().await, ["1"]);

        // the server has the map that the database has: the draft is signed
        write(&ctl, "delete from node_status").await;
        let own = HeldMap::Map(mark(&first));
        while_they_report(&ctl, &[7], own, sign())
            .await
            .expect("map 2");
        assert_eq!(numbers().await, ["1", "2"]);
    });
}

/// All servers of the cluster are gone, and the map has to change for the new ones. Then the person says that he knows it, with the
/// hash of a plan that says so.
#[test]
fn a_plan_without_a_word_of_a_server_says_so_in_its_hash() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let mut draft = Draft::on(&first, T0);
        draft.map.operator = "Nord".into();
        save_draft("trial", &draft).unwrap();
        let run = |dry_run, planned: Option<String>| {
            let ctl = &ctl;
            async move {
                apply(
                    ctl,
                    "trial",
                    "eu1",
                    1,
                    true,
                    dry_run,
                    false,
                    planned.as_deref(),
                )
                .await
            }
        };
        let hash = |a: &super::super::super::out::Action| {
            a.details["draft_hash"].as_str().map(String::from)
        };
        let silent = run(true, None).await.expect("a plan");
        assert!(
            silent.text().contains("no server says"),
            "{}",
            silent.text()
        );
        says(&ctl, 7, |facts| facts.map = HeldMap::Map(mark(&first))).await;
        let heard = run(true, None).await.expect("a plan");
        assert!(!heard.text().contains("no server says"), "{}", heard.text());
        assert_ne!(hash(&heard), hash(&silent));

        run(false, hash(&silent)).await.expect("he has read it");
        let row = super::super::rows::at(&ctl, "eu1", first.epoch + 1).await;
        assert!(row.unwrap().is_some(), "map 2 is signed");
    });
}

/// What the servers say after the question. RED when a report counts that lay there before it, or that its server did not sign.
#[test]
fn only_a_report_that_is_newer_than_the_question_is_an_answer() {
    let dir = tempfile::tempdir().unwrap();
    with_two_servers(dir.path(), |ctl| async move {
        let servers: Vec<Speaker> = [1, 2]
            .map(|server| Speaker {
                server,
                sign_pubkey: pubkey_of(server),
            })
            .into();
        let first = fixture::first("eu1", Rule::ONE_SERVER, T0);
        let second = first.successor(T0);
        let mut other = second.clone();
        other.operator = "Somebody else".into();
        let own = HeldMap::Map(mark(&second));
        let nobody = || ask_within(&ctl, &servers, Some(&second), SHORT);

        assert_eq!(nobody().await.unwrap(), Asked::Nobody, "no report at all");
        for server in [1, 2] {
            says(&ctl, server, |facts| facts.map = own).await;
        }
        assert_eq!(nobody().await.unwrap(), Asked::Nobody, "both are old");
        signs(&ctl, 1, &key_of(9), |facts| facts.said_at += 60).await;
        assert_eq!(
            nobody().await.unwrap(),
            Asked::Nobody,
            "a key of somebody else"
        );

        for server in [1, 2] {
            says(&ctl, server, |facts| facts.map = own).await;
        }
        let answer = |map: HeldMap| {
            let question = super::ask(&ctl, &servers, Some(&second));
            while_they_report(&ctl, &[1, 2], map, question)
        };
        assert_eq!(answer(own).await.unwrap(), Asked::NothingNewer);
        let held = |map: &ClusterMap| HeldEpoch {
            epoch: map.epoch,
            hash: Some(map_hash(map)),
            by: Holder::Server(1),
        };
        let another = answer(HeldMap::Map(mark(&other))).await.unwrap();
        assert_eq!(another, Asked::Another(held(&other)));
        let third = second.successor(T0);
        let Asked::Newer(newer) = answer(HeldMap::Map(mark(&third))).await.unwrap() else {
            panic!("map 3 is newer");
        };
        assert_eq!((newer.epoch, newer.hash), (3, Some(map_hash(&third))));
    });
}

/// Server 2 holds map 3 and reports two looks after server 1. RED when the answer of server 1 is enough.
#[test]
fn every_server_that_speaks_is_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    with_two_servers(dir.path(), |ctl| async move {
        let mut map = fixture::first("eu1", Rule::ONE_SERVER, T0);
        map.dcs.push(fixture::dc(1));
        for id in [1, 2] {
            map.servers.push(azlin_proto::placement::map::Server {
                sign_pubkey: pubkey_of(u64::from(id)),
                ..fixture::server(id, 1)
            });
        }
        let own = HeldMap::Map(mark(&map));
        for server in [1, 2] {
            says(&ctl, server, |facts| facts.map = own).await;
        }
        let newer = HeldMap::Map(mark(&map.successor(T0)));
        let servers = members(&map);
        let late = async {
            tokio::time::sleep(LOOK_EVERY * 3).await;
            report(&ctl, 2, newer).await;
            std::future::pending::<()>().await;
        };
        let asked = while_they_report(&ctl, &[1], own, ask(&ctl, &servers, Some(&map)));
        let asked = tokio::select! {
            asked = asked => asked.unwrap(),
            () = late => unreachable!("it waits for ever"),
        };
        assert!(
            matches!(asked, Asked::Newer(newer) if newer.by == Holder::Server(2)),
            "{asked:?}"
        );
    });
}

/// A new cluster has no map and no report, and nobody is waited for.
#[test]
fn the_first_map_of_a_new_cluster_waits_for_nobody() {
    let dir = tempfile::tempdir().unwrap();
    with_two_servers(dir.path(), |ctl| async move {
        let servers = registered(&ctl).await.unwrap();
        assert_eq!(servers.len(), 2);
        let started = std::time::Instant::now();
        assert_eq!(
            ask(&ctl, &servers, None).await.unwrap(),
            Asked::NothingNewer
        );
        assert!(started.elapsed() < ANSWER_WITHIN);
        // the database lost every map, and the servers hold map 1
        let first = HeldMap::Map(mark(&fixture::first("eu1", Rule::ONE_SERVER, T0)));
        says(&ctl, 1, |facts| facts.map = first).await;
        let asked = ask_within(&ctl, &servers, None, SHORT).await.unwrap();
        assert!(
            matches!(asked, Asked::Newer(held) if held.epoch == 1),
            "{asked:?}"
        );
    });
}
