use azlin_metrics::tally::{
    book::Book,
    cell::{day_of, hour_of, Cell, Key, ServerId},
    sketch::mark,
};

use super::*;

/// 2026-12-22 13:05 UTC
const NOW: u64 = 1_797_944_700;

fn sample(servers: u8) -> View {
    let mut book = Book::default();
    let mut cell = Cell::default();
    cell.count(count::REQUESTS, 1_234);
    cell.count(count::PAGES, 200);
    cell.count(count::ERRORS, 3);
    cell.hists.entry(times::ANSWER).or_default().count(1_000);
    cell.sketches.entry((crowds::PEOPLE, [1; 8])).or_default().raise(mark(77 << 40));
    for server in 0..servers {
        let id = ServerId([server; 8]);
        book.name(id, 1, &format!("web{server}"));
        book.join(&Key { start: day_of(hour_of(NOW)), span: Span::Day, server: id, subject: String::new() }, &cell, 0);
    }
    View::of(&book, &Ask::last(30, hour_of(NOW)))
}

#[test]
fn the_table_says_not_counted_for_a_day_without_a_server() {
    let text = table(&sample(2));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 1 + 30 + 1 + 1);
    assert!(lines[1].starts_with("2026-11-23") && lines[1].ends_with("not counted"), "{}", lines[1]);
    let today: Vec<&str> = lines[30].split_whitespace().collect();
    assert_eq!(today[..5], ["2026-12-22", "1", "400", "2468", "6"], "one visitor on both servers is one");
    assert_eq!(lines[32], "servers    web0, web1");
    let mut view = sample(1);
    view.missed.push("web7".to_string());
    assert!(table(&view).contains("\nnot in it  web7\n"));
}

#[test]
fn a_view_of_many_servers_and_a_year_fits_into_one_answer() {
    let mut view = sample(60);
    let row = view.all.rows[29].clone();
    for line in std::iter::once(&mut view.all).chain(&mut view.each) {
        line.rows = vec![row.clone(); 365];
    }
    let text = json_of(&view);
    assert!(text.len() <= MOST_JSON, "{}", text.len());
    let back = View::of_json(&serde_json::from_str(&text).unwrap()).unwrap();
    assert_eq!((back.all, back.each.len(), back.each[0].rows.len()), (view.all, 60, 0));
    assert_eq!(View::of_json(&serde_json::from_str(&json_of(&sample(3))).unwrap()), Some(sample(3)));
}

#[test]
fn every_number_of_a_site_has_a_column() {
    let text = sample(1).csv(&COLUMNS);
    assert!(text.starts_with("start_utc,server,visitors,pages,requests,bytes,"));
    let wide = text.lines().map(|line| line.split(',').count()).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(wide.into_iter().collect::<Vec<_>>(), [26]);
    let columns: Vec<What> = COLUMNS.iter().map(|(_, what)| *what).collect();
    for id in (1..=19).chain([count::MOST_SOCKETS]) {
        assert!(columns.contains(&What::Count(id)), "{id}");
    }
}

/// Two servers of a network that count for themselves, and one that is down.
#[cfg(all(feature = "install", unix))]
#[test]
fn a_network_is_asked_server_by_server_and_the_one_that_is_down_is_named() {
    use crate::{
        relay::remote::{tests::{home_with, server, LocalServer}, Servers},
        scripted::Scripted,
    };
    let dir = azul_storage::testing::TempDir::new("azproxy-numbers-net");
    let keys = Scripted::new(1);
    let of = |server: u8| {
        let mut book = Book::default();
        let mut cell = Cell::default();
        cell.count(count::REQUESTS, 100 * u64::from(server));
        cell.count(count::UP_SECONDS, 60);
        // No name: this server is in no signed list.
        book.join(&Key { start: day_of(hour_of(NOW)), span: Span::Day, server: ServerId([server; 8]), subject: String::new() }, &cell, 0);
        json_of(&View::of(&book, &Ask::last(30, hour_of(NOW))))
    };
    let homes = vec![server(&dir, "web1", &of(1), 0), server(&dir, "web2", &of(2), 0)];
    let home = home_with(&dir, &["web1", "web2", "web3"], &keys);
    let ssh = LocalServer { keys, homes, scripts: std::sync::Mutex::default() };
    let (view, answers) = fetch(&ssh, &home, &Servers::Network("main".to_string()), "pages.example.org", 30).unwrap();
    assert_eq!((answers.split().others, answers.end().code()), (vec!["web3"], 75));
    assert_eq!(view.all.total.get(count::REQUESTS), 300);
    assert_eq!(view.each.iter().map(|line| (line.name.as_str(), line.total.get(count::REQUESTS))).collect::<Vec<_>>(), [("web1", 100), ("web2", 200)]);
    assert_eq!(view.missed, ["web3"]);
    let asked = std::fs::read_to_string(dir.path().join("web1/args")).unwrap();
    assert!(asked.starts_with("numbers\n--site\npages.example.org\n--days\n30\n--json\n--root\n"), "{asked}");
    // A site that is not there is no reason to update the server.
    let refusal = super::view(&crate::store::Store::new(dir.path()), "other.example.org", 30, NOW).unwrap_err();
    assert_eq!((refusal.exit, refusal.code.as_str()), (2, "no-site"));
    let not_here = outcome::failure_to_value(&refusal).to_string();
    let homes = vec![server(&dir, "web1", &of(1), 0), server(&dir, "web2", &not_here, 2)];
    let ssh = LocalServer { keys: Scripted::new(1), homes, scripts: std::sync::Mutex::default() };
    let home = home_with(&dir, &["web1", "web2"], &ssh.keys);
    let (_, answers) = fetch(&ssh, &home, &Servers::Network("main".to_string()), "pages.example.org", 30).unwrap();
    assert_eq!(answers.end().code(), 1);
    let trouble = answers.rows()[1].1.trouble().unwrap();
    assert!(trouble.contains("is not a site of this server") && !trouble.contains("update"), "{trouble}");
    let none = LocalServer { keys: Scripted::new(1), homes: Vec::new(), scripts: std::sync::Mutex::default() };
    assert_eq!(fetch(&none, &home, &Servers::Network("main".to_string()), "pages.example.org", 30).unwrap_err().exit, 75);
}
