use super::*;
use crate::{
    outcome::End,
    serving::Gives,
    sitelist::{Monitor, PreviewInfo, ProxySites, VersionRef},
};

const HOST: &str = "a.test";
static QUICK: Patience = Patience { soon: Duration::from_millis(40), ready: Duration::from_millis(400), pause: Duration::from_millis(5) };

fn root(version: u64) -> [u8; 32] {
    [u8::try_from(version).unwrap(); 32]
}

fn named(version: u64) -> VersionRef {
    VersionRef { version, root: hex(&root(version)) }
}

/// A server that gives `gives` and holds the versions `kept` beside it.
fn row(gives: Option<Gives>, live: u64, kept: &[u64]) -> SiteInfo {
    SiteInfo { host: HOST.to_string(), mode: "staged".to_string(), live: Some(named(live)), staged: kept.iter().filter(|one| **one > live).map(|one| named(*one)).collect(), older: kept.iter().filter(|one| **one < live).map(|one| named(*one)).collect(), highest: 0, rollout: None, previews: PreviewInfo::default(), bytes: 1, changed: 1, follows: None, certificate: None, problem: None, publisher: None, approval: None, pinned: false, memory_index_bytes: 0, memory_body_bytes: 0, app_cache_bytes: 0, services: crate::service_state::Services::default(), monitor: Monitor { gives, ..Monitor::default() } }
}

fn live(version: u64) -> Gives {
    Gives { live: Some((version, root(version))), ..Gives::default() }
}

fn server(name: &str, sites: Result<Vec<SiteInfo>, String>) -> ProxySites {
    ProxySites { proxy: name.to_string(), address: String::new(), sites, memory: None, peers: None, disk: None }
}

/// The rows after a command that all of `servers` took, when a look finds what `found` gives for the number of the look.
fn after(servers: &[&str], want: &Want<'_>, mut found: impl FnMut(usize, &str) -> Result<Vec<SiteInfo>, String>) -> (Answers<()>, Vec<Vec<String>>) {
    let mut asked: Vec<Vec<String>> = Vec::new();
    let answers = settle(Answers::ask(servers, |_| Answer::Done(())), want, &QUICK, &mut |names| {
        asked.push(names.to_vec());
        let number = asked.len();
        Ok(Listing { proxies: names.iter().map(|name| server(name, found(number, name))).collect() })
    });
    (answers, asked)
}

/// The fault that this module is for: b never had v4, so a rollback changes nothing there, and both servers wrote the record.
#[test]
fn a_rollback_to_a_version_that_one_server_lacks_is_not_done_for_everybody() {
    let numbers = [(4, root(4))];
    let want = Want { host: HOST, everybody: Some(root(4)), numbers: &numbers, ..Want::default() };
    let (answers, _) = after(&["a", "b"], &want, |_, name| Ok(vec![if name == "a" { row(Some(live(4)), 4, &[5]) } else { row(Some(live(5)), 5, &[]) }]));
    assert!(answers.all_done().is_none());
    assert_eq!(answers.end(), End::NotDone);
    let words = words_of(HOST, &answers);
    assert!(words.contains("done on a, and not on every server") && words.contains("b: not done: v4 is not on this server, so it goes on with v5"), "{words}");
}

#[test]
fn a_server_that_does_not_run_gives_nobody_anything() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, _) = after(&["a"], &want, |_, _| Ok(vec![row(None, 5, &[])]));
    assert_eq!(answers.end(), End::NotDone, "the file is there, and no program");
    assert!(words_of(HOST, &answers).contains("azproxy does not run there"));
}

#[test]
fn a_server_is_asked_until_it_gives_the_version_and_the_ones_that_do_are_not_asked_again() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, asked) = after(&["a", "b"], &want, |number, name| Ok(vec![row(Some(live(if name == "a" || number > 2 { 5 } else { 4 })), 5, &[4])]));
    assert!(answers.all_done().is_some());
    assert_eq!(asked[0], ["a", "b"]);
    assert_eq!(asked[1..], [["b"], ["b"]]);
}

#[test]
fn a_server_that_goes_on_with_the_old_version_is_not_known_yet() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, asked) = after(&["a"], &want, |_, _| Ok(vec![row(Some(live(4)), 5, &[4])]));
    assert_eq!(answers.end(), End::NotKnown);
    assert!(asked.len() > 1);
    assert!(words_of(HOST, &answers).contains("still gives v4"));
}

#[test]
fn a_server_that_makes_its_pages_first_gets_more_time() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let began = Instant::now();
    let (answers, _) = after(&["a"], &want, |_, _| Ok(vec![row(Some(Gives { next: Some((5, root(5))), ..live(4) }), 4, &[5])]));
    assert!(began.elapsed() >= QUICK.ready);
    assert_eq!(answers.end(), End::NotKnown);
    assert!(words_of(HOST, &answers).contains("it makes v5 ready"));
}

#[test]
fn a_share_has_to_be_the_one_that_was_ordered() {
    let share = Some((25, root(5), root(4)));
    let want = Want { host: HOST, share, ..Want::default() };
    let gives = |share| Ok(vec![row(Some(Gives { share, ..live(4) }), 4, &[5])]);
    assert!(after(&["a"], &want, |_, _| gives(share)).0.all_done().is_some());
    for other in [None, Some((5, root(5), root(4)))] {
        assert_eq!(after(&["a"], &want, |_, _| gives(other)).0.end(), End::NotKnown);
    }
    let everybody = Want { host: HOST, everybody: Some(root(4)), ..Want::default() };
    assert_eq!(after(&["a"], &everybody, |_, _| gives(share)).0.end(), End::NotKnown, "a share that goes on is not everybody");
}

#[test]
fn a_server_that_falls_silent_after_the_order_is_not_done() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, _) = after(&["a", "b"], &want, |_, name| if name == "a" { Ok(vec![row(Some(live(5)), 5, &[])]) } else { Err("b did not answer".to_string()) });
    assert_eq!(answers.end(), End::NotKnown);
    assert!(matches!(&answers.rows()[1].1, Answer::Partly { left, .. } if matches!(&left[..], [Left::Open(reason)] if reason.why == Cause::NotSeen)));
    let whole = settle(Answers::ask(&["a"], |_| Answer::Done(())), &want, &QUICK, &mut |_| Err(Failure::usage("no list")));
    assert_eq!(whole.end(), End::NotKnown);
}

#[test]
fn a_server_that_did_not_take_the_order_is_not_asked_and_keeps_its_row() {
    let want = Want { host: HOST, kept: Some(root(5)), ..Want::default() };
    let first = Answers::ask(&["a", "b"], |name| if name == "a" { Answer::Done(()) } else { Answer::Refused(Reason::new(Cause::MemoryFull, "no room")) });
    let answers = settle(first, &want, &QUICK, &mut |names| {
        assert_eq!(names, ["a"]);
        Ok(Listing { proxies: vec![server("a", Ok(vec![row(None, 4, &[5])]))] })
    });
    assert_eq!(answers.rows()[0].1, Answer::Done(()), "a file that waits needs no running server");
    assert!(matches!(&answers.rows()[1].1, Answer::Refused(reason) if reason.why == Cause::MemoryFull));
}
