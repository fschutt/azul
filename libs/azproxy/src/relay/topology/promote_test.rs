use std::sync::atomic::Ordering::SeqCst;

use super::{super::fake::{connect, connect_admin, followers, FakeDb}, *};

fn quick() -> Pace {
    Pace { still: Duration::from_millis(20), wait: Duration::from_millis(200), step: Duration::from_millis(2) }
}

/// Servers that have a write already: one that never wrote tells no position.
fn started(count: usize) -> (Vec<Arc<FakeDb>>, Topology) {
    let (servers, topology) = followers(count);
    servers[0].advance(1);
    for server in &servers {
        server.at();
    }
    (servers, topology)
}

/// The switch with an administrator.
fn switch(servers: &[Arc<FakeDb>], topology: &Topology, name: &str, lost: bool) -> Result<Promoted, String> {
    let (site, admin) = (connect(servers), connect_admin(servers));
    promote(topology, name, lost, &Hands { site: &site, admin: Some(&admin) }, quick())
}

/// The switch with the user of the site alone.
fn alone(servers: &[Arc<FakeDb>], topology: &Topology, name: &str) -> Result<Promoted, String> {
    let site = connect(servers);
    promote(topology, name, false, &Hands { site: &site, admin: None }, quick())
}

fn roles(topology: &Topology) -> Vec<&'static str> {
    topology.nodes.iter().map(|node| node.role.word()).collect()
}

/// How many servers would take a write of the site.
fn open(servers: &[Arc<FakeDb>]) -> usize {
    servers.iter().filter(|one| !one.read_only.load(SeqCst) && !one.down.load(SeqCst)).count()
}

#[test]
fn a_switch_closes_the_old_primary_and_the_new_one_follows_nobody() {
    let (servers, topology) = started(3);
    servers[0].advance(40);
    let done = switch(&servers, &topology, "db2", false).unwrap();
    assert_eq!(roles(&done.topology), ["replica", "primary", "replica"]);
    assert_eq!((done.topology.epoch, open(&servers), servers[1].at()), (topology.epoch + 1, 1, 41));
    assert!(servers[1].source.lock().unwrap().is_none() && !servers[1].follows.load(SeqCst));
    assert!(done.notes.iter().any(|note| note.contains("let db3 follow db2")), "{:?}", done.notes);
    assert!(done.notes.iter().any(|note| note.contains("configuration files")), "{:?}", done.notes);
}

#[test]
fn a_replica_that_nobody_closed_stops_following_too() {
    let (servers, topology) = started(2);
    servers[1].read_only.store(false, SeqCst);
    switch(&servers, &topology, "db2", false).unwrap();
    assert!(servers[1].source.lock().unwrap().is_none(), "the leftovers of an old primary would be played into it");
    assert_eq!(open(&servers), 1);
}

#[test]
fn a_replica_that_does_not_get_there_changes_nothing() {
    let (servers, topology) = started(2);
    servers[0].advance(9);
    servers[1].stuck.store(true, SeqCst);
    let why = switch(&servers, &topology, "db2", false).unwrap_err();
    assert!(why.contains("did not get the last writes") && why.contains("Nothing was switched"), "{why}");
    assert!(!servers[0].read_only.load(SeqCst) && servers[1].read_only.load(SeqCst));
}

#[test]
fn an_old_primary_that_comes_back_with_leftovers_is_not_taken() {
    // db1 dies with 101 writes, db2 has 91 of them, takes over and makes 5 of its own.
    let (servers, topology) = started(2);
    servers[0].advance(90);
    servers[1].at();
    servers[1].stuck.store(true, SeqCst);
    servers[0].advance(10);
    servers[0].down.store(true, SeqCst);
    let after = switch(&servers, &topology, "db2", true).unwrap().topology;
    servers[1].advance(5);
    servers[0].down.store(false, SeqCst);
    servers[0].read_only.store(true, SeqCst);
    // It has the higher number, and not the five writes.
    assert!(servers[0].at() > servers[1].at());
    let why = switch(&servers, &after, "db1", false).unwrap_err();
    assert!(why.contains("did not get the last writes of db2") && why.contains("Nothing was switched"), "{why}");
    assert!(!servers[1].read_only.load(SeqCst));
    // Also when it follows the new primary now and has all of its writes: its own ten are more than the primary has.
    *servers[0].source.lock().unwrap() = Some(Arc::clone(&servers[1]));
    servers[0].follows.store(true, SeqCst);
    let why = switch(&servers, &after, "db1", false).unwrap_err();
    assert!(why.contains("went different ways"), "{why}");
    assert_eq!(open(&servers), 1);
}

#[test]
fn a_site_whose_user_writes_to_closed_servers_is_refused() {
    let (servers, topology) = started(2);
    for server in &servers {
        server.site_is_admin.store(true, SeqCst);
    }
    let why = switch(&servers, &topology, "db2", false).unwrap_err();
    assert!(why.contains("--admin") && !why.contains("45EA"), "{why}");
    assert!(!servers[0].read_only.load(SeqCst) && servers[1].read_only.load(SeqCst));
}

#[test]
fn without_an_administrator_the_provider_switches_first() {
    let (servers, topology) = started(2);
    let why = alone(&servers, &topology, "db2").unwrap_err();
    assert!(why.contains("may not close db1"), "{why}");
    assert_eq!(open(&servers), 1);
    // The provider did it: the old one closed, the new one open, and the new one has made writes since.
    servers[0].read_only.store(true, SeqCst);
    servers[1].read_only.store(false, SeqCst);
    servers[1].at();
    servers[1].advance(3);
    let done = alone(&servers, &topology, "db2").unwrap();
    assert_eq!(roles(&done.topology), ["replica", "primary"]);
    assert!(done.notes.iter().any(|note| note.contains("follows nobody")), "{:?}", done.notes);
}

#[test]
fn an_order_whose_answer_was_lost_is_taken_back() {
    let (servers, topology) = started(2);
    servers[0].loses_answer.store(true, SeqCst);
    let why = switch(&servers, &topology, "db2", false).unwrap_err();
    assert!(why.contains("db1 did not close") && why.contains("Nothing was switched"), "{why}");
    assert!(!servers[0].read_only.load(SeqCst), "it was closed, and nobody would have known");
}

#[test]
fn a_replica_that_opens_without_saying_so_is_closed_before_the_old_primary_opens() {
    let (servers, topology) = started(2);
    servers[1].loses_answer.store(true, SeqCst);
    let why = switch(&servers, &topology, "db2", false).unwrap_err();
    assert!(why.contains("Nothing was switched"), "{why}");
    assert!(!servers[0].read_only.load(SeqCst) && servers[1].read_only.load(SeqCst), "never two");
    assert!(servers[1].follows.load(SeqCst), "it follows again, so the next try can work");
    switch(&servers, &topology, "db2", false).unwrap();
}

#[test]
fn a_replica_that_cannot_be_opened_changes_nothing() {
    let (servers, topology) = started(2);
    servers[1].stays_closed.store(true, SeqCst);
    let why = switch(&servers, &topology, "db2", false).unwrap_err();
    assert!(why.contains("still closed") && why.contains("Nothing was switched"), "{why}");
    assert_eq!(open(&servers), 1);
}

#[test]
fn a_dead_primary_needs_the_word_lost_and_a_living_one_refuses_it() {
    let (servers, topology) = started(2);
    assert!(switch(&servers, &topology, "db2", true).unwrap_err().contains("answers"));
    servers[0].down.store(true, SeqCst);
    assert!(switch(&servers, &topology, "db2", false).unwrap_err().contains("--lost"));
    let done = switch(&servers, &topology, "db2", true).unwrap();
    assert_eq!(roles(&done.topology), ["replica", "primary"]);
    assert!(done.notes.iter().any(|note| note.contains("switched off")), "{:?}", done.notes);
}

#[test]
fn what_the_replica_received_is_applied_before_it_opens() {
    let (servers, topology) = started(2);
    servers[0].advance(6);
    servers[1].at();
    servers[1].stuck.store(true, SeqCst);
    // Three writes were confirmed and handed over, and the primary died before the replica applied them.
    servers[1].waiting.lock().unwrap().extend([(1, 8), (1, 9), (1, 10)]);
    servers[0].down.store(true, SeqCst);
    switch(&servers, &topology, "db2", true).unwrap();
    assert_eq!(servers[1].at(), 10);
}

#[test]
fn a_connection_with_a_name_is_drained_stopped_and_forgotten() {
    for lost in [false, true] {
        let (servers, topology) = started(2);
        *servers[1].source_name.lock().unwrap() = "from_db1".to_string();
        servers[1].stuck.store(true, SeqCst);
        if lost {
            servers[1].waiting.lock().unwrap().extend([(1, 2), (1, 3)]);
        }
        servers[0].down.store(lost, SeqCst);
        switch(&servers, &topology, "db2", lost).unwrap();
        assert!(servers[1].source.lock().unwrap().is_none() && !servers[1].follows.load(SeqCst));
        assert_eq!(servers[1].at(), if lost { 3 } else { 1 });
    }
}

#[test]
fn a_primary_that_is_started_again_in_the_meantime_is_not_lost() {
    let (servers, topology) = started(2);
    servers[0].down.store(true, SeqCst);
    *servers[1].wakes.lock().unwrap() = Some(Arc::clone(&servers[0]));
    let why = switch(&servers, &topology, "db2", true).unwrap_err();
    assert!(why.contains("db1 answers again") && why.contains("Nothing was switched"), "{why}");
    assert_eq!(open(&servers), 1);
}

#[test]
fn a_broken_wire_is_no_missing_right() {
    let (servers, topology) = started(2);
    servers[0].down.store(true, SeqCst);
    servers[1].mute.store(true, SeqCst);
    let why = switch(&servers, &topology, "db2", true).unwrap_err();
    assert!(why.contains("could not be read") && servers[1].read_only.load(SeqCst), "{why}");
    // Without the right nobody knows what was not applied, and then nothing opens either.
    servers[1].mute.store(false, SeqCst);
    let site = connect(&servers);
    let why = promote(&topology, "db2", true, &Hands { site: &site, admin: None }, quick()).unwrap_err();
    assert!(why.contains("may not see the replication") && servers[1].read_only.load(SeqCst), "{why}");
}

#[test]
fn half_a_write_of_a_dead_primary_is_not_waited_for() {
    let (servers, topology) = started(2);
    servers[1].half_a_write.store(true, SeqCst);
    servers[0].down.store(true, SeqCst);
    switch(&servers, &topology, "db2", true).unwrap();
}

#[test]
fn replicas_that_log_only_their_own_writes_do_not_refuse_each_other() {
    // db2 and db3 were both the primary once. Each has all writes, and each lists only its own.
    let (servers, topology) = started(3);
    for (server, id) in [(&servers[1], 2), (&servers[2], 3)] {
        server.logs_own_only.store(true, SeqCst);
        server.log.lock().unwrap().insert(0, (id, 1));
    }
    servers[0].down.store(true, SeqCst);
    switch(&servers, &topology, "db2", true).unwrap();
}

#[test]
fn the_replica_with_the_most_is_the_one_that_is_taken() {
    let (servers, topology) = started(3);
    servers[0].advance(5);
    assert_eq!(servers[2].at(), 6);
    servers[1].stuck.store(true, SeqCst);
    servers[0].down.store(true, SeqCst);
    assert!(switch(&servers, &topology, "db2", true).unwrap_err().contains("promote db3"));
    assert!(servers[1].read_only.load(SeqCst));
    switch(&servers, &topology, "db3", true).unwrap();
}

#[test]
fn only_a_replica_can_be_promoted() {
    let (servers, topology) = started(2);
    assert!(switch(&servers, &topology, "db1", false).is_err());
    assert!(switch(&servers, &topology, "nobody", false).is_err());
}

#[test]
fn a_replica_whose_sources_cannot_be_read_forgets_the_usual_one_and_the_person_is_told() {
    let (servers, topology) = started(2);
    servers[1].mute.store(true, SeqCst);
    let done = switch(&servers, &topology, "db2", false).unwrap();
    assert!(servers[1].source.lock().unwrap().is_none() && !servers[1].follows.load(SeqCst));
    assert!(done.notes.iter().any(|note| note.contains("db2 still knows whom it followed")), "{:?}", done.notes);
}

/// As MariaDB 11.4 does with `slave_parallel_threads = 4`: "has read all relay log", and four writes were not applied yet.
#[test]
fn a_replica_with_several_threads_is_waited_for() {
    let (servers, topology) = started(2);
    servers[1].has_workers.store(true, SeqCst);
    servers[1].waiting.lock().unwrap().extend([(1, 2), (1, 3), (1, 4)]);
    servers[0].down.store(true, SeqCst);
    let done = switch(&servers, &topology, "db2", true).unwrap();
    assert_eq!(servers[1].at(), 4, "nothing that it received is lost");
    assert!(!done.notes.iter().any(|note| note.contains("GTIDs")), "{:?}", done.notes);
}

#[test]
fn a_replica_that_cannot_say_what_it_applied_is_watched_for_the_whole_time() {
    let (servers, topology) = started(2);
    servers[1].by_place.store(true, SeqCst);
    servers[1].half_a_write.store(true, SeqCst);
    servers[0].down.store(true, SeqCst);
    let begun = Instant::now();
    let done = switch(&servers, &topology, "db2", true).unwrap();
    assert!(begun.elapsed() >= quick().wait - quick().step);
    assert!(done.notes.iter().any(|note| note.contains("db2 tells no GTIDs")), "{:?}", done.notes);
}
