//! No azul types here: the pages, their fetches and the slots' states, tested without a window.

use super::*;
use crate::model::{self, Body, Head};

fn keys(fetches: &[Fetch]) -> Vec<&str> {
    fetches.iter().map(|f| f.key.as_str()).collect()
}

fn args(fetches: &[Fetch], key: &str) -> Vec<String> {
    fetches
        .iter()
        .find(|f| f.key == key)
        .map(|f| f.args.clone())
        .unwrap_or_default()
}

fn v(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn status_doc() -> Parsed {
    model::parse(include_str!("../../fixtures/status.json"), Some(0))
}

#[test]
fn every_page_has_a_name_a_title_an_icon_and_a_place() {
    for (i, page) in Page::ALL.iter().enumerate() {
        assert_eq!(page.index(), i);
        assert_eq!(Page::at(i), *page);
        assert_eq!(Page::named(page.name()), Some(*page));
        assert!(!page.title().is_empty() && !page.icon().is_empty(), "{page:?}");
        assert!(page.name().chars().all(|c| c.is_ascii_lowercase()), "{page:?}");
    }
    assert_eq!(Page::named("SelfTest"), Some(Page::SelfTest), "any case");
    assert_eq!(Page::named("nope"), None);
    assert_eq!(Page::at(99), Page::Help, "past the end: the last");
    assert_eq!(Page::default(), Page::Overview);
}

#[test]
fn the_sidebar_lists_every_page_once_in_groups_or_as_a_part_of_its_host() {
    let listed = Page::listed();
    for page in Page::ALL {
        let rows = listed.iter().filter(|p| **p == page).count();
        match (page.host(), page) {
            (Some(host), _) => {
                assert_eq!(rows, 0, "{page:?} shows under {host:?}");
                assert!(host.guests().iter().any(|(p, _)| *p == page), "{host:?} lists {page:?}");
                assert!(listed.contains(&host), "{host:?} is listed");
                assert_eq!(page.row(), host);
            }
            // the light in the sidebar's head opens it: no second row for the same page
            (None, Page::Local) => assert_eq!(rows, 0),
            (None, _) => {
                assert_eq!(rows, 1, "{page:?}");
                assert_eq!(page.row(), page);
            }
        }
    }
    assert_eq!(listed.len(), 17);
    assert_eq!(listed[0], Page::Overview);
    assert_eq!(
        &listed[listed.len() - 3..],
        &[Page::Setup, Page::Settings, Page::Help],
        "Setup, Settings and Help at the bottom"
    );
    let headings: Vec<&str> = NAV.iter().filter_map(|g| g.title).collect();
    assert_eq!(headings.len(), 5, "a few groups: {headings:?}");
    // the Disks page's list of disks is Servers & disks' Disks: one place for it
    assert_eq!(Page::Disks.alias(0), Some((Page::Servers, 1)));
    assert_eq!(Page::Disks.alias(1), None, "Locate is its own");
    assert_eq!(SERVERS_SECTIONS[1].name, "disks");
}

#[test]
fn each_page_fetches_its_commands() {
    let f = Filters::default();
    assert_eq!(keys(&Page::Overview.fetches(&f)), ["status", "placement"]);
    assert_eq!(args(&Page::Overview.fetches(&f), "status"), v(&["status"]));
    assert_eq!(keys(&Page::Connections.fetches(&f)), ["connections"]);
    let capacity = Page::Capacity.fetches(&f);
    assert_eq!(keys(&capacity), ["capacity-map", "capacity", "buckets"], "Growth reads the map; no provider set up");
    let with_provider = Filters { providers: true, ..Filters::default() };
    let capacity = Page::Capacity.fetches(&with_provider);
    assert_eq!(keys(&capacity), ["capacity-map", "capacity", "providers", "buckets"]);
    assert_eq!(args(&capacity, "providers"), v(&["providers", "status"]));
    assert_eq!(args(&Page::Logs.fetches(&f), "logs"), v(&["logs", "--since", "24h"]));
    assert_eq!(keys(&Page::Disks.fetches(&f)), ["disks", "disk-life"], "the SMART rows and the lifecycle");
    assert_eq!(
        keys(&Page::Network.fetches(&f)),
        ["failover", "vswitch", "dns-stale"],
        "the checks run on a button; the failover domain's, the vSwitch's and the stale names' state shows"
    );
    assert!(Page::SelfTest.fetches(&f).is_empty(), "the test runs on a button");
    assert_eq!(
        keys(&Page::Keys.fetches(&f)),
        ["secrets-status", "secrets-list", "cert-status"]
    );
    assert_eq!(args(&Page::Keys.fetches(&f), "secrets-list"), v(&["secrets", "list"]));
    assert_eq!(args(&Page::Customers.fetches(&f), "reports"), v(&["reports"]));
    assert_eq!(args(&Page::Releases.fetches(&f), "rollout"), v(&["rollout", "status"]));
    assert_eq!(
        keys(&Page::Local.fetches(&f)),
        ["dev-quick", "dev-keys", "dev-logs", "dev-rebalance", "dev-stack"]
    );
    assert_eq!(
        args(&Page::Local.fetches(&f), "dev-stack"),
        v(&["dev", "stack", "status"]),
        "the Local stack card: each part's state"
    );
    assert_eq!(args(&Page::Local.fetches(&f), "dev-rebalance"), v(&["dev", "rebalance"]));
    assert_eq!(args(&Page::Local.fetches(&f), "dev-quick"), v(&["dev", "status", "--quick"]));
    assert_eq!(
        keys(&Page::Settings.fetches(&f)),
        ["config", "dev-status", "node-config", "local-report"]
    );
    assert_eq!(args(&Page::Settings.fetches(&f), "local-report"), v(&["dev", "settings"]));
    assert_eq!(args(&Page::Settings.fetches(&f), "dev-status"), v(&["dev", "status"]));
}

#[test]
fn the_logs_and_customers_controls_change_their_fetches() {
    let logs = Filters {
        logs_since: 0,
        logs_level: 1,
        logs_node: " n1 ".to_string(),
        ..Filters::default()
    };
    assert_eq!(
        args(&Page::Logs.fetches(&logs), "logs"),
        v(&["logs", "--since", "1h", "--node", "n1", "--level", "warn"])
    );
    let all = Filters {
        reports_all: true,
        ..Filters::default()
    };
    assert_eq!(args(&Page::Customers.fetches(&all), "reports"), v(&["reports", "all"]));
    let incidents = Filters {
        customers_tab: 1,
        incident_days: 30,
        ..Filters::default()
    };
    assert_eq!(
        args(&Page::Customers.fetches(&incidents), "incidents"),
        v(&["incident", "list", "--days", "30"])
    );
    let links = Filters {
        customers_tab: 2,
        ..Filters::default()
    };
    assert_eq!(args(&Page::Customers.fetches(&links), "links"), v(&["link", "list"]));
}

#[test]
fn the_customers_page_lists_payment_events_and_authority_requests() {
    let names: Vec<&str> = Page::Customers.sections().iter().map(|x| x.name).collect();
    assert_eq!(names.len(), 8);
    assert_eq!(&names[3..6], ["payments", "authority", "cash"]);
    // cash by post: the checkouts waiting (a code is checked on demand)
    let cash = Filters { customers_tab: 5, ..Filters::default() };
    assert_eq!(keys(&Page::Customers.fetches(&cash)), ["cash-list"]);
    let payments = Filters {
        customers_tab: 3,
        ..Filters::default()
    };
    assert_eq!(keys(&Page::Customers.fetches(&payments)), ["payments"]);
    assert_eq!(args(&Page::Customers.fetches(&payments), "payments"), v(&["payments", "list"]));
    let every = Filters {
        customers_tab: 3,
        payments_all: true,
        ..Filters::default()
    };
    assert_eq!(
        args(&Page::Customers.fetches(&every), "payments"),
        v(&["payments", "list", "--all"])
    );
    let authority = Filters {
        customers_tab: 4,
        ..Filters::default()
    };
    assert_eq!(keys(&Page::Customers.fetches(&authority)), ["authority"]);
    assert_eq!(
        args(&Page::Customers.fetches(&authority), "authority"),
        v(&["authority", "list"])
    );
    let answered = Filters {
        customers_tab: 4,
        authority_all: true,
        ..Filters::default()
    };
    assert_eq!(
        args(&Page::Customers.fetches(&answered), "authority"),
        v(&["authority", "list", "--all"])
    );
    assert!(!Filters::default().payments_all && !Filters::default().authority_all);
}

#[test]
fn a_slot_keeps_its_document_while_it_refetches_and_after_a_failed_refetch() {
    let mut s = Slot::default();
    assert!(s.doc.is_none() && s.running.is_none());
    s.begin(7, v(&["status"]));
    assert_eq!(s.running, Some(7));
    assert!(s.finish(7, status_doc(), 100));
    assert!(s.running.is_none() && s.error.is_none());
    assert!(matches!(s.doc.as_ref().map(|d| &d.body), Some(Body::Status(_))));
    assert_eq!(s.fetched_at, Some(100));

    s.begin(8, v(&["status"]));
    assert!(s.doc.is_some(), "kept while it refetches");
    let failure = Failure {
        head: Head::default(),
        kind: "unreachable".to_string(),
        message: "sqld".to_string(),
        ..Failure::default()
    };
    assert!(s.finish(8, Parsed::Error(failure), 130));
    assert!(s.doc.is_some(), "kept after a failed refetch");
    assert_eq!(s.error.as_ref().map(|e| e.kind.as_str()), Some("unreachable"));
    assert_eq!(s.fetched_at, Some(100), "the data is still from 100");

    assert!(!s.finish(8, status_doc(), 140), "no job runs: nothing to take");
    s.begin(9, v(&["status"]));
    assert!(!s.finish(8, status_doc(), 150), "an older job's answer is dropped");
    assert_eq!(s.running, Some(9));
    assert!(s.finish(9, Parsed::Bad("garbage".to_string()), 160));
    assert_eq!(s.error.as_ref().map(|e| e.kind.as_str()), Some("failed"), "bad output is a failure");
}

#[test]
fn a_page_fetches_again_when_its_data_is_older_than_half_a_minute() {
    let mut s = Slot::default();
    assert!(s.stale(100), "never fetched");
    s.begin(1, v(&["status"]));
    assert!(!s.stale(100), "a fetch runs");
    s.finish(1, status_doc(), 100);
    assert!(!s.stale(100 + STALE_SECS));
    assert!(s.stale(101 + STALE_SECS));
}

#[test]
fn the_local_page_reveals_the_test_drives_secrets_only_when_asked() {
    let hidden = Filters::default();
    assert!(!hidden.dev_secrets);
    assert_eq!(args(&Page::Local.fetches(&hidden), "dev-keys"), v(&["dev", "keys"]));
    let shown = Filters {
        dev_secrets: true,
        ..Filters::default()
    };
    assert_eq!(
        args(&Page::Local.fetches(&shown), "dev-keys"),
        v(&["dev", "keys", "--show-secrets"])
    );
    assert_eq!(keys_fetch(&shown).key, "dev-keys");
    assert_eq!(Page::named("local"), Some(Page::Local));
    assert_eq!(Page::Local.title(), "azctl-page-local");
}

/// A1-12: the sub-pages were opened by number (`Some((Page::Setup, 13))`, `Act::Section(Page::Servers,
/// 2)`, `customers_tab == 7`), so inserting a screen into a `*_SECTIONS` array before an existing
/// one silently sent "Setup / Backups" of a runbook to the restore drill. Every sub-page is
/// found by its name now (`pages::place`, worked out when the program is built): the names of a
/// page are its own and each is found where it stands.
#[test]
fn a1_12_every_sub_page_is_found_by_its_name_where_it_stands() {
    use crate::pages::{index_of, place};
    for page in Page::ALL {
        let sections = page.sections();
        let mut names: Vec<&str> = sections.iter().map(|x| x.name).collect();
        for (i, x) in sections.iter().enumerate() {
            assert_eq!(index_of(sections, x.name), i, "{}: {}", page.name(), x.name);
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), sections.len(), "{}: a sub-page name twice", page.name());
    }
    // the places other code opens, with the names they stand for
    for (page, at, name) in [
        (Page::Servers, place::SERVERS_ADD, "add"),
        (Page::Servers, place::SERVERS_DISKS, "disks"),
        (Page::Keys, place::KEYS_REPO, "repo"),
        (Page::Keys, place::KEYS_TOKENS, "tokens"),
        (Page::Logs, place::LOGS_NODE, "node"),
        (Page::Disks, place::DISKS_LOCATE, "locate"),
        (Page::Customers, place::CUSTOMERS_BANS, "bans"),
        (Page::Customers, place::CUSTOMERS_INCIDENTS, "incidents"),
        (Page::Capacity, place::CAPACITY_BUCKETS, "buckets"),
        (Page::Prices, place::PRICES_COMPUTE, "compute"),
        (Page::Setup, place::SETUP_BACKUPS, "backups"),
        (Page::Setup, place::SETUP_CLOUD, "cloud"),
        (Page::Setup, place::SETUP_CONTROL, "control"),
        (Page::Settings, place::SETTINGS_SETUP, "setup"),
    ] {
        assert_eq!(page.sections()[at].name, name, "{}", page.name());
    }
    assert_eq!(SETTINGS_SETUP, place::SETTINGS_SETUP);
    assert_eq!(Page::Disks.alias(place::DISKS_DISKS), Some((Page::Servers, place::SERVERS_DISKS)));
}

/// A1-12, the gate: no source file of the window opens a sub-page of a page that has several by a
/// number. A comment is not looked at; a page with no sub-pages may be given 0.
#[test]
fn a1_12_no_code_opens_a_sub_page_by_a_number() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut todo = vec![dir];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).expect("src").flatten() {
            let path = entry.path();
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if path.is_dir() {
                if name != "tests" {
                    todo.push(path);
                }
            } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") {
                files.push(path);
            }
        }
    }
    let mut offenders = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path).expect("a source file");
        let code: String = text
            .lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        let mut rest = code.as_str();
        while let Some(at) = rest.find("Page::") {
            rest = &rest[at + "Page::".len()..];
            let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            let after = rest[name.len()..].trim_start();
            let Some(after) = after.strip_prefix(',') else { continue };
            let digits: String = after.trim_start().chars().take_while(char::is_ascii_digit).collect();
            let ends = after.trim_start()[digits.len()..].trim_start().starts_with(')');
            let page = Page::ALL.iter().find(|p| format!("{p:?}") == name);
            if !digits.is_empty() && ends && page.is_some_and(|p| p.sections().len() > 1) {
                offenders.push(format!("{}: (Page::{name}, {digits})", path.display()));
            }
        }
    }
    assert!(offenders.is_empty(), "a sub-page opened by a number (use pages::place): {offenders:#?}");
}
