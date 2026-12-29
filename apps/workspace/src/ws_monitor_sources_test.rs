use azworkspace_core::{mesh_fake::FakeMesh, runs_fake::FakeRuns, site_day::SiteDay};

use super::*;
use crate::ws_site_backend::Said;

const NOW: u64 = 1_800_000_000;

/// Answers for the network `main`; every other one is not reachable.
struct Site;

impl SiteBackend for Site {
    fn is_sample(&self) -> bool {
        true
    }
    fn day(&self, _network: &str, _host: &str) -> Result<SiteDay, Words> {
        unreachable!("one question for all sites")
    }
    fn every_day(&self, network: &str) -> Result<Vec<SiteDay>, Words> {
        match network {
            "main" | "second" => Ok(vec![SiteDay::sample("shop.example.org", NOW, false), SiteDay::sample(&format!("{network}.example.org"), NOW, false)]),
            _ => Err(Words::new("azworkspace-pages-backend-unreachable")),
        }
    }
    fn alerts(&self, network: &str) -> Result<Board, Words> {
        match network {
            "main" | "second" => Ok(Board { v: azlin_watch::board::FORM, network: network.to_string(), ..Board::default() }),
            _ => Err(Words::new("azworkspace-pages-backend-unreachable")),
        }
    }
    fn numbers(&self, _network: &str, _host: &str, _days: u32) -> Result<azworkspace_core::site_numbers::tally::View, Words> {
        unreachable!()
    }
    fn changes(&self, _network: &str, _host: Option<&str>) -> Result<crate::ws_changes::Seen, Words> {
        unreachable!()
    }
    fn relay(&self, _network: &str, _host: &str, _words: &[&str]) -> Result<Vec<Said>, Words> {
        unreachable!()
    }
}

#[test]
fn the_pages_of_every_network_are_read_once_and_a_network_that_does_not_answer_takes_nothing_away() {
    let read = |networks: &[&str], waits: bool| Pages { site: Arc::new(Site), networks: networks.iter().map(ToString::to_string).collect(), waits, now: NOW }.read();
    let names = |networks: &[&str]| read(networks, false).unwrap().into_iter().map(|one| one.name).collect::<Vec<_>>();
    assert_eq!(names(&["main", "gone", "second"]), ["shop.example.org", "main.example.org", "second.example.org"]);
    assert_eq!(read(&["gone"], false).unwrap_err().key, "azworkspace-pages-backend-unreachable");
    assert_eq!(read(&[], false).unwrap_err().key, "azworkspace-gap-pages-none");
    assert_eq!(read(&["gone"], true), Ok(Vec::new()), "nobody opened the keyring: nothing is known, nothing is wrong");
}

#[test]
fn the_runners_are_the_machines_and_this_computer() {
    let read = |mesh: FakeMesh| Runners { mesh: Arc::new(mesh), runs: Arc::new(FakeRuns::default()), here: "desk".to_string(), now: NOW }.read();
    let found = read(FakeMesh::sample(NOW)).unwrap();
    assert_eq!(found.len(), FakeMesh::sample(NOW).machines().unwrap().list.len());
    assert!(found.iter().any(|one| one.reach == azworkspace_core::metrics::source_other::Reach::Answers));
}

#[test]
fn the_watch_is_read_in_every_network_and_on_this_computer_and_a_network_that_is_not_reached_takes_nothing_away() {
    let read = |networks: &[&str], waits: bool, own: OwnBoard| Watched { pages: Pages { site: Arc::new(Site), networks: networks.iter().map(ToString::to_string).collect(), waits, now: NOW }, own, kept: Boards::default() }.read();
    let names = |found: Outcome<Vec<Board>>| found.unwrap().into_iter().map(|board| board.network).collect::<Vec<_>>();
    let here: OwnBoard = || Ok(Some(Board { network: "builds".to_string(), ..Board::default() }));
    assert_eq!(names(read(&["main", "gone", "second"], false, here)), ["builds", "main", "second"]);
    assert_eq!(names(read(&["main"], true, here)), ["builds"], "nobody opened the keyring: the servers are not asked");
    assert_eq!(read(&["gone"], false, || Ok(None)).unwrap_err().key, "azworkspace-pages-backend-unreachable");
    assert_eq!(read(&[], false, || Ok(None)).unwrap_err().key, "azworkspace-gap-watch-none");
}
