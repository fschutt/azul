//! An entry goes out of the way on every server, or no order goes out at all.

use std::cell::RefCell;

use azlin_metasafety::Stuck;
use azlin_proto::admin_doc::{GroupState, MetaLog};
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::Rule;

use super::super::out::{kind_of, HalfDone};
use super::*;

/// Some time in 2026.
const NOW: LeaderTime = LeaderTime::from_secs(1_798_700_000);

/// The entry that all of these tests are about.
const FIFTY: LogIndex = LogIndex::new(50);

fn entry(index: u64) -> Stuck {
    Stuck {
        index: LogIndex::new(index),
        entry: EntryHash::of(format!("entry {index}").as_bytes()),
    }
}

/// A cluster of the servers 1, 2 and 3.
fn map() -> ClusterMap {
    fixture::grid(1, 3, 1, Rule::ONE_SERVER, fixture::even)
}

/// A server as it stands to the log. It takes an order by the rules of `azlin_metasafety::Guard`.
#[derive(Debug, Clone, Default)]
struct Server {
    applied: u64,
    stuck: Option<Stuck>,
    waiting: Vec<Stuck>,
    passed: Vec<Stuck>,
    group: Vec<u64>,
    /// It gives no status.
    silent: bool,
    /// The answer to the next order gets lost, after the order was carried out.
    loses_an_answer: bool,
    /// It refuses every order.
    refuses: bool,
    /// Its answer to a status has this in the place of the document about the log.
    says: Option<Option<MetaLog>>,
}

impl Server {
    /// It applies entries, and this is the last one.
    fn at(applied: u64) -> Server {
        Server {
            applied,
            group: vec![1, 2, 3],
            ..Server::default()
        }
    }

    fn stuck_at(index: u64) -> Server {
        Server {
            stuck: Some(entry(index)),
            ..Server::at(index - 1)
        }
    }

    fn silent() -> Server {
        Server {
            silent: true,
            ..Server::default()
        }
    }

    fn log(&self) -> Option<MetaLog> {
        let name = |at: &Stuck| LogEntryName {
            index: at.index.get(),
            entry: at.entry.to_string(),
        };
        self.says.clone().unwrap_or_else(|| {
            Some(MetaLog {
                applied: self.applied,
                stuck: self.stuck.as_ref().map(name),
                skips: self.waiting.iter().map(name).collect(),
                state: Some(GroupState {
                    servers: self.group.clone(),
                    passed_over: self.passed.iter().map(name).collect(),
                }),
                writes: Default::default(),
            })
        })
    }

    fn skip(&mut self, at: Stuck) -> MetaSkipAnswer {
        let applied = self.applied;
        if at.index.get() <= applied {
            return MetaSkipAnswer::BehindUs { applied };
        }
        if self.waiting.contains(&at) {
            return MetaSkipAnswer::WaitedAlready;
        }
        self.waiting.push(at);
        MetaSkipAnswer::Waits
    }

    fn retry(&mut self, at: Stuck) -> MetaRetryAnswer {
        let applied = self.applied;
        if self.waiting.contains(&at) {
            return MetaRetryAnswer::SkipWaits;
        }
        if self.stuck != Some(at) {
            return MetaRetryAnswer::NotStuck { applied };
        }
        self.stuck = None;
        MetaRetryAnswer::TriesAgain
    }

    /// The Raft core starts again: the server passes over what it has the word for.
    fn goes_on(&mut self) {
        while let Some(at) = self
            .waiting
            .iter()
            .copied()
            .find(|at| at.index.get() == self.applied + 1)
        {
            self.waiting.retain(|other| *other != at);
            self.passed.push(at);
            self.applied += 1;
            self.stuck = None;
        }
    }
}

/// The servers, and every order that came to one of them.
struct Cluster {
    servers: RefCell<BTreeMap<u64, Server>>,
    orders: RefCell<Vec<u64>>,
    /// Another run took the lease over.
    taken_over: bool,
}

impl Cluster {
    /// The servers 1, 2, 3 and so on.
    fn of(servers: impl IntoIterator<Item = Server>) -> Cluster {
        Cluster {
            servers: RefCell::new((1..).zip(servers).collect()),
            orders: RefCell::default(),
            taken_over: false,
        }
    }

    fn change(&self, server: u64, how: impl FnOnce(&mut Server)) {
        how(self.servers.borrow_mut().get_mut(&server).unwrap());
    }

    fn all_go_on(&self) {
        self.servers
            .borrow_mut()
            .values_mut()
            .for_each(Server::goes_on);
    }

    /// The servers that got an order since the last time.
    fn orders(&self) -> Vec<u64> {
        std::mem::take(&mut *self.orders.borrow_mut())
    }
}

impl Door for Cluster {
    async fn status(&self, server: u64) -> Result<NodeAdminStatus, String> {
        let servers = self.servers.borrow();
        let there = servers.get(&server).filter(|there| !there.silent);
        let there = there.ok_or("it does not answer (test)")?;
        Ok(NodeAdminStatus {
            node_id: server,
            meta_log: there.log(),
            ..Default::default()
        })
    }

    async fn order(&self, server: u64, route: Route, body: &Value) -> Result<String, NoOrder> {
        let mut servers = self.servers.borrow_mut();
        let there = servers.get_mut(&server).unwrap();
        self.orders.borrow_mut().push(server);
        if there.refuses {
            return Err(NoOrder::Refused(
                "it does not know the map key yet (test)".into(),
            ));
        }
        let answer = if route == Route::MetaSkip {
            let asked: MetaSkipRequest = serde_json::from_value(body.clone()).unwrap();
            let signed = SignedSkip::from_bytes(asked.signed.as_bytes()).unwrap();
            let record = SkipRecord::from_bytes(&signed.record).unwrap();
            let (index, entry) = (record.index, record.entry);
            json!(there.skip(Stuck { index, entry }))
        } else {
            assert_eq!(route, Route::MetaRetry);
            let asked: LogEntryName = serde_json::from_value(body.clone()).unwrap();
            json!(there.retry(entry_of(&asked).unwrap()))
        };
        if std::mem::take(&mut there.loses_an_answer) {
            return Err(NoOrder::NotKnown("the connection broke (test)".into()));
        }
        Ok(answer.to_string())
    }

    async fn is_ours(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.taken_over, "another run has the lease (test)");
        Ok(())
    }
}

fn place() -> SkipPlace {
    place_of(fixture::CLUSTER).unwrap()
}

/// `azctl meta skip 50` without the questions to the person: what it finds, and the orders.
async fn skip_fifty(cluster: &Cluster, map: &ClusterMap) -> anyhow::Result<ToSkip> {
    let heard = ask(cluster, map, FIFTY).await;
    let found = to_skip(map, place(), FIFTY, DayStart::of(NOW), &heard)?;
    if let ToSkip::Send(record, order) = &found {
        let key = fixture::map_key(1);
        let bytes = record.to_bytes();
        let signed = SignedSkip {
            signature: key.sign_skip(&bytes).unwrap(),
            key: key.public().map_key_id(),
            record: bytes,
        };
        let signed = String::from_utf8(signed.to_bytes()).unwrap();
        send_skip(cluster, map, record, order, signed).await?;
    }
    Ok(found)
}

async fn retry_fifty(cluster: &Cluster, map: &ClusterMap) -> anyhow::Result<Vec<u64>> {
    let heard = ask(cluster, map, FIFTY).await;
    let (entry, order) = to_retry(map, FIFTY, &heard)?;
    let index = FIFTY;
    send_retry(cluster, map, Stuck { index, entry }, &order).await?;
    Ok(order)
}

/// The command says no with these words, and no order went out.
fn is_refused<T: std::fmt::Debug>(cluster: &Cluster, answer: anyhow::Result<T>, words: &[&str]) {
    let why = format!("{:#}", answer.unwrap_err());
    for word in words {
        assert!(why.contains(word), "{word:?} is not in: {why}");
    }
    assert!(cluster.orders().is_empty(), "an order went out: {why}");
}

/// Servers 1 and 2 stop at entry 50, server 3 is two entries behind. It gets the word first: it would try the entry when it gets there.
/// Then all three go on, and the command has no more to do.
#[tokio::test]
async fn every_server_passes_the_entry_over() {
    let map = map();
    let cluster = Cluster::of([Server::stuck_at(50), Server::stuck_at(50), Server::at(47)]);
    skip_fifty(&cluster, &map).await.unwrap();
    assert_eq!(cluster.orders(), [3, 1, 2]);

    cluster.all_go_on();
    cluster.change(3, |server| {
        server.applied = 49;
        server.goes_on();
    });
    let passed = |server: &Server| server.applied == 50 && server.passed == [entry(50)];
    assert!(cluster.servers.borrow().values().all(passed));
    assert_eq!(skip_fifty(&cluster, &map).await.unwrap(), ToSkip::Done);
    assert!(cluster.orders().is_empty());
}

/// Server 3 applied the entry with a newer release. A skip on the others would leave them without something that server 3 has.
#[tokio::test]
async fn an_entry_that_a_server_applied_is_not_passed_over() {
    let map = map();
    for ahead in [Server::at(50), Server::at(70), Server::stuck_at(60)] {
        let cluster = Cluster::of([Server::stuck_at(50), Server::stuck_at(50), ahead]);
        let answer = skip_fifty(&cluster, &map).await;
        is_refused(&cluster, answer, &["s3 (server 3) applied entry 50"]);
    }
}

/// A server that does not say how it stands to the entry may have applied it: it is silent, its release is an old one, it cannot read its
/// metadata, or it names an entry with a hash that is none.
#[tokio::test]
async fn a_server_that_does_not_say_how_it_stands_stops_the_command() {
    let map = map();
    let unread = MetaLog {
        applied: 49,
        ..MetaLog::default()
    };
    let no_hash = MetaLog {
        stuck: Some(LogEntryName {
            index: 50,
            entry: "ab".into(),
        }),
        state: Some(GroupState::default()),
        ..unread.clone()
    };
    let says = |log| Server {
        says: Some(log),
        ..Server::at(49)
    };
    for (server, why) in [
        (Server::silent(), "does not answer"),
        (says(None), "its release does not say"),
        (says(Some(unread)), "cannot read its own metadata"),
        (says(Some(no_hash)), "does not read"),
    ] {
        let cluster = Cluster::of([Server::stuck_at(50), server, Server::at(49)]);
        let answer = skip_fifty(&cluster, &map).await;
        assert_eq!(kind_of(answer.as_ref().unwrap_err()), out::UNREACHABLE);
        is_refused(&cluster, answer, &["s2 (server 2)", why]);
        is_refused(&cluster, retry_fifty(&cluster, &map).await, &[why]);
    }
}

/// Server 4 gets the log, but the map does not name it. It counts all the same, whether it answers or not.
#[tokio::test]
async fn a_server_of_the_group_that_the_map_does_not_name_is_asked_too() {
    let map = map();
    let cluster_with = |fourth: Server| {
        let mut first = Server::stuck_at(50);
        first.group.push(4);
        Cluster::of([first, Server::stuck_at(50), Server::at(49), fourth])
    };
    let cluster = cluster_with(Server::at(50));
    let answer = skip_fifty(&cluster, &map).await;
    is_refused(&cluster, answer, &["server 4 applied entry 50"]);

    let cluster = cluster_with(Server::silent());
    let answer = skip_fifty(&cluster, &map).await;
    is_refused(&cluster, answer, &["server 4: it does not answer"]);

    let cluster = cluster_with(Server::stuck_at(50));
    skip_fifty(&cluster, &map).await.unwrap();
    assert_eq!(cluster.orders(), [3, 1, 2, 4]);
}

/// Server 3 burned down, and the operator took it out of the cluster. The others still name it, and its silence does not hold them up.
/// If it is there after all and has applied the entry, that counts.
#[tokio::test]
async fn a_server_that_was_taken_out_does_not_hold_the_others_up() {
    let mut map = map();
    map.servers[2].state = ServerState::Removed;
    let cluster = Cluster::of([Server::stuck_at(50), Server::stuck_at(50), Server::silent()]);
    let heard = ask(&cluster, &map, FIFTY).await;
    assert_eq!(heard.left_out, [3]);
    assert!(heard.left_out(&map)[0].starts_with("s3 (server 3) was taken out"));
    skip_fifty(&cluster, &map).await.unwrap();
    assert_eq!(cluster.orders(), [1, 2]);

    let cluster = Cluster::of([Server::stuck_at(50), Server::stuck_at(50), Server::at(50)]);
    let answer = skip_fifty(&cluster, &map).await;
    is_refused(&cluster, answer, &["s3 (server 3) applied"]);
}

/// Server 2 does not know the map key yet and says no. Server 1 has the word already, and the error says so. Once server 2 knows the key,
/// the same command goes on with the rest.
#[tokio::test]
async fn a_run_that_breaks_off_goes_on_where_it_was() {
    let map = map();
    let cluster = Cluster::of([
        Server::stuck_at(50),
        Server {
            refuses: true,
            ..Server::stuck_at(50)
        },
        Server::stuck_at(50),
    ]);
    let why = skip_fifty(&cluster, &map).await.unwrap_err();
    assert_eq!(cluster.orders(), [1, 2], "server 3 gets no order");
    assert_eq!(kind_of(&why), out::REFUSED);
    let half = why.downcast_ref::<HalfDone>().unwrap();
    assert_eq!(half.completed, ["s1 (server 1) passes entry 50 over"]);
    assert_eq!(half.next.as_deref(), Some("azctl meta skip 50"));

    // server 1 is behind the entry by then, and nobody may try the entry again
    cluster.all_go_on();
    let answer = retry_fifty(&cluster, &map).await;
    is_refused(&cluster, answer, &["s1 (server 1) passed entry 50 over"]);
    cluster.change(2, |server| server.refuses = false);
    skip_fifty(&cluster, &map).await.unwrap();
    assert_eq!(cluster.orders(), [2, 3]);
}

/// The connection breaks after server 1 took the word. The error says that it may have it, and does not say that it has not.
#[tokio::test]
async fn an_order_without_an_answer_may_have_been_carried_out() {
    let map = map();
    let loses = Server {
        loses_an_answer: true,
        ..Server::stuck_at(50)
    };
    let cluster = Cluster::of([loses, Server::stuck_at(50), Server::stuck_at(50)]);
    let why = skip_fifty(&cluster, &map).await.unwrap_err();
    assert_eq!(kind_of(&why), out::UNREACHABLE);
    let half = why.downcast_ref::<HalfDone>().unwrap();
    assert!(
        half.completed[0].starts_with("MAY HAVE BEEN DONE: s1"),
        "{half:?}"
    );
    assert_eq!(cluster.orders(), [1]);
    skip_fifty(&cluster, &map).await.unwrap();
    assert_eq!(cluster.orders(), [2, 3]);
}

/// Between the question and the order server 1 moved on. When it passed the entry over, that is what was wanted. When it applied it, the
/// run ends there: the others get no word.
#[tokio::test]
async fn a_server_that_moved_on_in_between_is_looked_at_again() {
    let map = map();
    let record = SkipRecord {
        place: place(),
        index: FIFTY,
        entry: entry(50).entry,
        day: DayStart::of(NOW),
    };
    let signed = SignedSkip {
        signature: vec![1],
        key: fixture::map_key(1).public().map_key_id(),
        record: record.to_bytes(),
    };
    let signed = String::from_utf8(signed.to_bytes()).unwrap();
    let passed = Server {
        passed: vec![entry(50)],
        ..Server::at(60)
    };
    let cluster = Cluster::of([passed, Server::stuck_at(50), Server::stuck_at(50)]);
    let sent = send_skip(&cluster, &map, &record, &[1, 2, 3], signed.clone()).await;
    sent.unwrap();
    assert_eq!(cluster.orders(), [1, 2, 3]);

    let cluster = Cluster::of([Server::at(60), Server::stuck_at(50), Server::stuck_at(50)]);
    let sent = send_skip(&cluster, &map, &record, &[1, 2, 3], signed).await;
    let why = format!("{:#}", sent.unwrap_err());
    assert!(why.contains("it applied it in the meantime"), "{why}");
    assert_eq!(cluster.orders(), [1]);
}

/// The disks of the servers 1 and 2 were the fault. They try the entry again, and server 3, which has applied it, gets no order.
#[tokio::test]
async fn only_the_servers_that_stand_at_the_entry_try_it_again() {
    let map = map();
    let cluster = Cluster::of([Server::stuck_at(50), Server::stuck_at(50), Server::at(55)]);
    assert_eq!(retry_fifty(&cluster, &map).await.unwrap(), [1, 2]);
    assert_eq!(cluster.orders(), [1, 2]);
    assert!(cluster
        .servers
        .borrow()
        .values()
        .all(|server| server.stuck.is_none()));
    let answer = retry_fifty(&cluster, &map).await;
    is_refused(&cluster, answer, &["no server stops at entry 50"]);
}

/// Server 3 has the word that the entry is passed over. If server 1 applied it now, it would have what server 3 lacks.
#[tokio::test]
async fn an_entry_that_one_server_passes_over_is_tried_by_none() {
    let map = map();
    let has_the_word = Server {
        waiting: vec![entry(50)],
        ..Server::at(48)
    };
    let cluster = Cluster::of([
        Server::stuck_at(50),
        Server::stuck_at(50),
        has_the_word.clone(),
    ]);
    let answer = retry_fifty(&cluster, &map).await;
    is_refused(
        &cluster,
        answer,
        &["s3 (server 3) passed entry 50 over", "azctl meta skip 50"],
    );

    // the word came there after all servers were asked: the run ends at once
    let cluster = Cluster::of([has_the_word, Server::stuck_at(50), Server::stuck_at(50)]);
    let sent = send_retry(&cluster, &map, entry(50), &[1, 2, 3]).await;
    let why = format!("{:#}", sent.unwrap_err());
    assert!(why.contains("s1 (server 1) has the signed word"), "{why}");
    assert_eq!(cluster.orders(), [1]);
}

/// Another run took the lease over, for example because this computer slept. No order of this one goes out any more.
#[tokio::test]
async fn a_run_that_lost_its_lease_gives_no_order() {
    let map = map();
    let mut cluster = Cluster::of([1, 2, 3].map(|_| Server::stuck_at(50)));
    cluster.taken_over = true;
    let answer = skip_fifty(&cluster, &map).await;
    is_refused(&cluster, answer, &["another run has the lease"]);
    let answer = retry_fifty(&cluster, &map).await;
    is_refused(&cluster, answer, &["another run has the lease"]);
}

/// The person mistyped the number. The answer names the entry that a server does stop at.
#[tokio::test]
async fn a_wrong_number_is_answered_with_the_right_one() {
    let map = map();
    let cluster = Cluster::of([1, 2, 3].map(|_| Server::stuck_at(47)));
    let answer = skip_fifty(&cluster, &map).await;
    let words = ["no server stops at entry 50", "stops at entry 47"];
    is_refused(&cluster, answer, &words);
}
