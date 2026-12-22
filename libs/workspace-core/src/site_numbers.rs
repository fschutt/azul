//! The visitors and the load of one site over days, months and years, as its servers counted them: what the Visitors and Load screens of the
//! Pages section show.
//!
//! The rows are those of `azproxy numbers --site HOST --json` ([`azlin_metrics::tally::View`]); this module reads the numbers a screen asks
//! for out of a row, and has a made-up site for the pictures and the tests. A step that no server counted is `None` everywhere: a gap in a
//! graph, an empty field in a file, and never a zero.

pub use azlin_metrics::tally;

use azlin_metrics::tally::{
    book::Book,
    cell::{day_of, hour_of, Cell, Key, ServerId, Span},
    count::{self, crowds, names, times},
    sketch::mark,
    top::Counter,
    view::{Ask, Line, Row, View, What},
};

/// The times a screen offers, in days.
pub static RANGES: [u32; 5] = [1, 7, 30, 90, 365];

/// The columns of the exported file: the ones `azproxy numbers --csv rows` writes.
pub static COLUMNS: [(&str, What); 16] = [
    ("visitors", What::Crowd(crowds::PEOPLE)),
    ("pages", What::Count(count::PAGES)),
    ("requests", What::Count(count::REQUESTS)),
    ("bytes", What::Count(count::BYTES)),
    ("from_memory", What::Count(count::FROM_MEMORY)),
    ("rendered", What::Count(count::RENDERED)),
    ("in_browser", What::Count(count::IN_BROWSER)),
    ("errors", What::Count(count::ERRORS)),
    ("median_ms", What::Time(times::ANSWER, 0)),
    ("p95_ms", What::Time(times::ANSWER, 1)),
    ("robots", What::Crowd(crowds::ROBOTS)),
    ("robot_requests", What::Count(count::ROBOT_REQUESTS)),
    ("sign_ins", What::Count(count::SIGN_INS)),
    ("functions", What::Count(count::FUNCTIONS)),
    ("sql_statements", What::Count(count::SQL)),
    ("seconds_up", What::Count(count::UP_SECONDS)),
];

/// One number of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Number {
    Visitors,
    Pages,
    Requests,
    Errors,
    /// Errors in percent of the requests.
    ErrorShare,
    FromMemory,
    Rendered,
    InBrowser,
    /// The median and the 95 % of the time of an answer, in milliseconds.
    Half,
    Most,
    /// The same for a statement of the database and for a server function.
    SqlMost,
    FunctionMost,
}

/// The number of a row; `None` where nothing was counted that could say it.
#[must_use]
pub fn of(row: &Row, number: Number) -> Option<f64> {
    let count = |id| Some(row.get(id) as f64);
    let time = |id: u8, at: usize| row.times.get(&id).and_then(|two| two.get(at)).map(|micros| *micros as f64 / 1_000.0);
    match number {
        Number::Visitors => row.crowds.get(&crowds::PEOPLE).map(|people| *people as f64).or(Some(0.0)),
        Number::Pages => count(count::PAGES),
        Number::Requests => count(count::REQUESTS),
        Number::Errors => count(count::ERRORS),
        Number::ErrorShare => Some(row.get(count::REQUESTS)).filter(|all| *all > 0).map(|all| row.get(count::ERRORS) as f64 * 100.0 / all as f64),
        Number::FromMemory => count(count::FROM_MEMORY),
        Number::Rendered => count(count::RENDERED),
        Number::InBrowser => count(count::IN_BROWSER),
        Number::Half => time(times::ANSWER, 0),
        Number::Most => time(times::ANSWER, 1),
        Number::SqlMost => time(times::SQL, 1),
        Number::FunctionMost => time(times::FUNCTION, 1),
    }
}

/// The course of a number: for each step its start, in seconds since 1970, and the value.
#[must_use]
pub fn course(view: &View, line: &Line, number: Number) -> Vec<(u64, Option<f64>)> {
    line.rows.iter().enumerate().map(|(at, row)| (view.start(at), row.as_ref().and_then(|row| of(row, number)))).collect()
}

/// The visitors of a day, on average over the days that were counted. The one that runs is not over: it counts only when there is no other.
#[must_use]
pub fn visitors_a_day(view: &View) -> Option<u64> {
    if view.step == Span::Hour {
        return view.all.total.crowds.get(&crowds::PEOPLE).copied();
    }
    let of_days = |rows: &[Option<Row>]| rows.iter().flatten().filter_map(|row| of(row, Number::Visitors)).collect::<Vec<f64>>();
    let mut days = of_days(&view.all.rows[..view.all.rows.len().saturating_sub(1)]);
    if days.is_empty() {
        days = of_days(&view.all.rows);
    }
    (!days.is_empty()).then(|| (days.iter().sum::<f64>() / days.len() as f64).round() as u64)
}

/// The steps that nobody counted, or that a server missed between its first and its last one: their sums are too small. The last step still
/// runs. A server that is new, or that was taken away, missed nothing before and after.
#[must_use]
pub fn steps_with_a_server_missing(view: &View) -> usize {
    let running = view.all.rows.len().saturating_sub(1);
    let mut gaps = std::collections::BTreeSet::new();
    let ends = |line: &Line| Some((line.rows.iter().position(Option::is_some)?, line.rows.iter().rposition(Option::is_some)?));
    for (line, last) in view.each.iter().filter_map(|line| Some((line, ends(line)?.1))).chain([(&view.all, running)]) {
        let Some((first, _)) = ends(line) else { continue };
        gaps.extend((first..last.min(running)).filter(|at| line.rows[*at].is_none()));
    }
    gaps.len()
}

/// A made-up site on two servers for the last `days` days: people come by day, more on some days than on others; one server was off for two
/// days, and a week ago nobody counted for a day.
#[must_use]
pub fn sample(days: u32, now: u64) -> View {
    let hour = hour_of(now);
    let ask = Ask::last(days, hour);
    let mut book = Book::default();
    let today = day_of(hour);
    for (number, name) in [(1u8, "pages-1"), (2, "pages-2")] {
        let server = ServerId([number; 8]);
        book.name(server, 1, name);
        for back in 0..days {
            let start = today.saturating_sub(back * 24);
            let is_off = back == 6 || number == 2 && (17..19).contains(&back);
            if is_off {
                continue;
            }
            let busy = 60 + u64::from((back * 37 + 11) % 50) + if back % 7 < 2 { 0 } else { 55 };
            let whole = made_up(u64::from(back), busy * 24, number);
            book.join(&Key { start, span: Span::Day, server, subject: String::new() }, &whole, 0);
            for at in (0..24).filter(|at| ask.step == Span::Hour && start + at <= hour) {
                let share = [6u64, 4, 3, 3, 4, 8, 18, 34, 52, 64, 70, 74, 78, 76, 72, 70, 66, 60, 54, 46, 38, 28, 18, 10][at as usize];
                let mut cell = made_up(u64::from(back), busy * share / 40, number);
                (cell.sketches, cell.tops) = Default::default();
                book.join(&Key { start: start + at, span: Span::Hour, server, subject: String::new() }, &cell, 0);
            }
        }
    }
    View::of(&book, &ask)
}

/// The numbers of `requests` requests.
fn made_up(day: u64, requests: u64, server: u8) -> Cell {
    let mut cell = Cell::default();
    let pages = requests / 5;
    for (id, value) in [
        (count::UP_SECONDS, 3_600),
        (count::REQUESTS, requests),
        (count::BYTES, requests * 18_400),
        (count::ANSWERED, requests * 93 / 100),
        (count::REDIRECTED, requests * 4 / 100),
        (count::REFUSED, requests * 3 / 100 - requests / 300),
        (count::ERRORS, requests / 300),
        (count::FROM_MEMORY, requests * 81 / 100),
        (count::RENDERED, requests * 7 / 100),
        (count::IN_BROWSER, requests * 12 / 100),
        (count::PAGES, pages),
        (count::ROBOT_REQUESTS, requests / 9),
        (count::SQL, requests / 4),
        (count::SIGN_INS, requests / 900),
        (count::MOST_SOCKETS, 4 + requests % 9),
    ] {
        cell.count(id, value);
    }
    let answers = cell.hists.entry(times::ANSWER).or_default();
    // Most answers come from memory, some are made by the app.
    for at in 0..200u64 {
        let micros = if at % 100 < 88 { 180 + at * 3 } else { 52_000 + (at * 7 + day * 5) % 40 * 1_000 };
        answers.0[azlin_metrics::tally::hist::band(micros)] += (requests / 200).max(1);
    }
    let people = cell.sketches.entry((crowds::PEOPLE, day.to_be_bytes())).or_default();
    // A third of the visitors is on both servers.
    for one in 0..pages / 4 {
        let who = if one % 3 == 0 { one } else { one + (u64::from(server) << 32) };
        people.raise(mark((who + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (who + 7).wrapping_mul(0xBF58_476D_1CE4_E5B9).rotate_left(31)));
    }
    let mut paths = Counter::default();
    for (at, path) in ["/", "/preise", "/blog/umzug-ohne-stress", "/kontakt", "/blog/kisten-packen", "/team", "/blog", "/impressum", "/angebot", "/jobs", "/faq"].iter().enumerate() {
        paths.note(path, (pages / (at as u64 + 2)).max(1), &[1, 2, 3]);
    }
    cell.tops.insert(names::PATHS, paths.list(3));
    let mut sites = Counter::default();
    for (at, site) in ["www.google.com", "duckduckgo.com", "www.bing.com", "news.example"].iter().enumerate() {
        sites.note(site, (pages / (at as u64 * 3 + 3)).max(1), &[1, 2, 3]);
    }
    cell.tops.insert(names::REFERRERS, sites.list(3));
    cell
}

#[cfg(test)]
#[path = "site_numbers_test.rs"]
mod tests;
