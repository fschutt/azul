//! The run of `azctl pay deliver`, with a payments site and a storage in memory. The site keeps the rules of the real one
//! (`azlin_token::settle`): a page has a few accounts, and an entitlement is owed until the storage has it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use azlin_proto::b64;

use super::*;

const T: i64 = 1_767_100_000;
/// The accounts of a page.
const PAGE: usize = 2;

fn key() -> SharedKey {
    SharedKey::parse(&b64(&[1; 32]), For::Settle).unwrap()
}

fn at() -> UnixSecs<WorkerClock> {
    UnixSecs::new(T)
}

/// An account in the books: the number of its entitlement, and the one that the storage has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Row {
    version: u64,
    has: u64,
}

#[derive(Default)]
struct Books {
    rows: BTreeMap<String, Row>,
    /// Deliveries that nobody has read.
    unread: u32,
    /// How often the operator was told that somebody pays for nothing.
    told: u32,
    asked: u32,
}

/// The payments site. The entitlement of account 1 with number 7 is the text `1 7`, and signed it is `signed 1 7`.
struct Payments {
    books: Mutex<Books>,
}

impl Payments {
    fn with(rows: &[(&str, u64, u64)]) -> Payments {
        let rows = rows
            .iter()
            .map(|(account, version, has)| {
                let row = Row {
                    version: *version,
                    has: *has,
                };
                ((*account).to_string(), row)
            })
            .collect();
        Payments {
            books: Mutex::new(Books {
                rows,
                ..Books::default()
            }),
        }
    }

    fn row(&self, account: &str) -> Row {
        self.books.lock().unwrap().rows[account]
    }

    fn does(books: &mut Books, work: Work) -> Did {
        let page = |after: Option<String>, books: &Books, owed: bool| {
            let after = after.unwrap_or_default();
            let behind = books
                .rows
                .iter()
                .filter(|(account, row)| **account > after && (!owed || row.version > row.has));
            let page: Vec<(String, Row)> = behind
                .take(PAGE)
                .map(|(account, row)| (account.clone(), *row))
                .collect();
            let next = (page.len() == PAGE).then(|| page[PAGE - 1].0.clone());
            (page, next)
        };
        match work {
            Work::Heard => {
                let booked = books.unread.min(20);
                books.unread -= booked;
                Did::Heard {
                    booked,
                    junk: 0,
                    wait: 0,
                    more: books.unread > 0,
                }
            }
            Work::Tick => Did::Tick { problems: 0 },
            Work::Owed { told, after } => {
                for Told { account, said } in told {
                    let row = books.rows.get_mut(&account).unwrap();
                    match said {
                        Delivered::Has { version } => row.has = version,
                        Delivered::HasAnother { newest } => row.version = newest + 1,
                        Delivered::Never { version, .. } => {
                            row.has = version;
                            books.told += 1;
                        }
                    }
                }
                let (page, next) = page(after, books, true);
                let papers = page.into_iter().map(|(account, row)| Paper {
                    claims: format!("{account} {}", row.version),
                    version: row.version,
                    account,
                    seal: String::new(),
                });
                Did::Owed {
                    papers: papers.collect(),
                    not_noted: 0,
                    next,
                }
            }
            Work::Again { after } => {
                let (page, next) = page(after, books, false);
                for (account, _) in &page {
                    books.rows.get_mut(account).unwrap().version += 1;
                }
                Did::Again {
                    accounts: page.len() as u32,
                    next,
                }
            }
        }
    }
}

impl Site for Payments {
    async fn call(&self, name: &str, input: &Value) -> anyhow::Result<Value> {
        let mut books = self.books.lock().unwrap();
        books.asked += 1;
        assert!(books.asked < 100, "it asks without an end");
        let ask = input["ask"].as_str().unwrap();
        let answer = match name {
            "pay.settle" => {
                assert!(key().fits(ask, input["seal"].as_str().unwrap()));
                let Ask { at, work } = serde_json::from_str(ask).unwrap();
                assert_eq!(at.get(), T);
                serde_json::to_string(&Payments::does(&mut books, work))
            }
            "pay.sign" => {
                let ToSign::Owed { papers } = serde_json::from_str(ask).unwrap() else {
                    panic!("nobody invites here");
                };
                let signed = papers
                    .iter()
                    .map(|one| b64(format!("signed {}", one.claims).as_bytes()));
                serde_json::to_string(&Signed {
                    papers: signed.collect(),
                })
            }
            name => panic!("{name}"),
        };
        Ok(json!({ "answer": answer.unwrap() }))
    }
}

/// A storage: the number that it has of each account.
#[derive(Default)]
struct Servers {
    has: Mutex<BTreeMap<String, u64>>,
    /// It takes nothing for these.
    refuses: BTreeSet<&'static str>,
    /// These were deleted.
    erased: BTreeSet<&'static str>,
    /// It answers so many times, and then no more.
    answers: Option<Mutex<u32>>,
}

impl Servers {
    fn number(&self, account: &str) -> Option<u64> {
        self.has.lock().unwrap().get(account).copied()
    }
}

impl Storage for Servers {
    async fn put(&self, paper: Vec<u8>) -> Put {
        if let Some(answers) = &self.answers {
            let mut left = answers.lock().unwrap();
            if *left == 0 {
                return Put::NoAnswer("nobody answers".to_string());
            }
            *left -= 1;
        }
        let text = String::from_utf8(paper).unwrap();
        let [signed, account, number] = text.split(' ').collect::<Vec<_>>()[..] else {
            panic!("{text}");
        };
        assert_eq!(signed, "signed", "it takes nothing else");
        let number: u64 = number.parse().unwrap();
        if self.refuses.contains(account) {
            return Put::Refused("the plan does not fit".to_string());
        }
        if self.erased.contains(account) {
            return Put::Never(WhyNever::Erased);
        }
        let mut has = self.has.lock().unwrap();
        match has.get(account) {
            Some(newer) if *newer > number => Put::Higher(*newer),
            Some(_) | None => {
                has.insert(account.to_string(), number);
                Put::Has
            }
        }
    }
}

async fn run(site: &Payments, storage: &Servers) -> Round {
    let desk = Desk {
        site,
        key: &key(),
        clock: &at,
    };
    desk.round(storage).await.unwrap()
}

#[tokio::test]
async fn what_was_paid_for_reaches_the_storage() {
    let site = Payments::with(&[
        ("1", 1, 0),
        ("2", 5, 4),
        ("3", 2, 2),
        ("4", 1, 0),
        ("5", 1, 0),
    ]);
    site.books.lock().unwrap().unread = 45;
    let storage = Servers::default();
    let round = run(&site, &storage).await;
    assert_eq!((round.booked, round.brought, round.refused), (45, 4, 0));
    assert!(round.is_whole());
    for (account, number) in [("1", Some(1)), ("2", Some(5)), ("3", None), ("5", Some(1))] {
        assert_eq!(storage.number(account), number, "{account}");
    }
    let again = run(&site, &storage).await;
    assert_eq!(
        (again.booked, again.brought),
        (0, 0),
        "the site has heard of all of them"
    );
}

/// Account 1 comes first in the list each time, and the storage refuses it each time.
#[tokio::test]
async fn an_entitlement_that_is_refused_does_not_hold_the_others_up() {
    let site = Payments::with(&[("1", 1, 0), ("2", 1, 0), ("3", 1, 0)]);
    let storage = Servers {
        refuses: BTreeSet::from(["1"]),
        ..Servers::default()
    };
    let round = run(&site, &storage).await;
    assert_eq!((round.brought, round.refused), (2, 1));
    assert!(!round.is_whole());
    assert_eq!(site.row("1").has, 0, "it comes again");
    assert_eq!(site.row("3").has, 1);
}

/// RED when an entitlement for a deleted account is brought once a minute for ever: no run would be whole any more, and nobody
/// would look at the next one that fails.
#[tokio::test]
async fn an_entitlement_for_a_deleted_account_comes_once() {
    let site = Payments::with(&[("1", 1, 0), ("2", 1, 0)]);
    let storage = Servers {
        erased: BTreeSet::from(["1"]),
        ..Servers::default()
    };
    let round = run(&site, &storage).await;
    assert_eq!((round.brought, round.never, round.refused), (1, 1, 0));
    assert!(round.is_whole());
    assert!(text(&round).contains("never gets"), "{}", text(&round));
    let round = run(&site, &storage).await;
    assert_eq!((round.brought, round.never), (0, 0));
    assert_eq!(site.books.lock().unwrap().told, 1);
}

/// The storage goes away in the middle. What it took is written down, and the rest comes with the next run.
#[tokio::test]
async fn a_storage_that_stops_answering_costs_no_entitlement() {
    let site = Payments::with(&[("1", 1, 0), ("2", 1, 0), ("3", 1, 0)]);
    let storage = Servers {
        answers: Some(Mutex::new(1)),
        ..Servers::default()
    };
    let round = run(&site, &storage).await;
    assert_eq!(round.brought, 1);
    assert_eq!(round.storage.as_deref(), Some("nobody answers"));
    assert_eq!((site.row("1").has, site.row("2").has), (1, 0));
    let up = Servers::default();
    assert_eq!(run(&site, &up).await.brought, 2);
}

/// The books came back from a backup, and the storage has number 9. The next run brings number 10.
#[tokio::test]
async fn a_storage_that_has_a_higher_number_gets_one_above_it() {
    let site = Payments::with(&[("1", 3, 2)]);
    let storage = Servers::default();
    storage.has.lock().unwrap().insert("1".to_string(), 9);
    let round = run(&site, &storage).await;
    assert_eq!((round.brought, round.refused), (0, 0));
    run(&site, &storage).await;
    assert_eq!(storage.number("1"), Some(10));
}

#[tokio::test]
async fn after_a_theft_every_account_gets_a_new_one() {
    let site = Payments::with(&[("1", 1, 1), ("2", 5, 5), ("3", 2, 2)]);
    let desk = Desk {
        site: &site,
        key: &key(),
        clock: &at,
    };
    assert_eq!(desk.all_again().await.unwrap(), 3);
    let storage = Servers::default();
    assert_eq!(run(&site, &storage).await.brought, 3);
    assert_eq!(storage.number("2"), Some(6));
}

/// Two runs at the same time are two computers with this timer. The second one finds nothing, or brings the same thing.
#[tokio::test]
async fn a_second_computer_with_the_timer_does_no_harm() {
    let site = Payments::with(&[("1", 1, 0), ("2", 1, 0), ("3", 1, 0)]);
    let storage = Servers::default();
    let (one, two) = tokio::join!(run(&site, &storage), run(&site, &storage));
    assert!(one.is_whole() && two.is_whole());
    assert_eq!(site.row("3").has, 1);
}

#[test]
fn the_payments_are_asked_with_tls_or_on_this_computer() {
    for good in [
        "https://pay.example",
        "https://pay.example/",
        "http://127.0.0.1:8080",
    ] {
        assert!(LiveSite::at(good).is_ok(), "{good}");
    }
    for bad in [
        "http://pay.example",
        "https://pay.example/pay",
        "https://pay.example?a=b",
        "https://me@pay.example",
        "pay.example",
        "",
    ] {
        assert!(LiveSite::at(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_file_without_a_key_is_named_and_not_shown() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settle.key");
    assert!(key_in(&file, For::Settle).is_err());
    std::fs::write(&file, "c2VjcmV0").unwrap();
    let why = key_in(&file, For::Settle).err().unwrap().to_string();
    assert!(
        why.contains("settle.key") && !why.contains("c2VjcmV0"),
        "{why}"
    );
    std::fs::write(&file, format!("{}\n", b64(&[1; 32]))).unwrap();
    assert!(key_in(&file, For::Settle)
        .unwrap()
        .fits("a", &key().seal("a")));
}
