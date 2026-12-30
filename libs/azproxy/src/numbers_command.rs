//! `azproxy numbers --site HOST`: what the servers counted, as a table, as JSON for AzWorkspace, or as CSV. On a server it reads the folder
//! of the site; from the owner's computer it asks each server of the network and puts the answers together.

use std::{fmt::Write as _, io::Write, path::Path};

use azdrive_cli::tools::exit::Failure;
use azlin_metrics::tally::{
    cell::Span,
    count::{self, crowds, names, times},
    shelf::{self, date_of},
    view::{Ask, Line, Row, View, What},
};

use crate::{
    args::Parsed,
    cli::{say, Env},
    outcome::{self, Answers, End},
    store::{valid_site_name, Store},
};

/// The days that are shown when nobody says how many.
const DAYS: u32 = 30;
/// Five years.
const MOST_DAYS: u32 = 1826;
/// The most bytes of the JSON of a view: over that the rows of the single servers are left out.
const MOST_JSON: usize = 900 * 1024;

/// The columns of the CSV.
pub static COLUMNS: [(&str, What); 24] = [
    ("visitors", What::Crowd(crowds::PEOPLE)),
    ("pages", What::Count(count::PAGES)),
    ("requests", What::Count(count::REQUESTS)),
    ("bytes", What::Count(count::BYTES)),
    ("from_memory", What::Count(count::FROM_MEMORY)),
    ("rendered", What::Count(count::RENDERED)),
    ("in_browser", What::Count(count::IN_BROWSER)),
    ("status_2xx", What::Count(count::ANSWERED)),
    ("status_3xx", What::Count(count::REDIRECTED)),
    ("status_4xx", What::Count(count::REFUSED)),
    ("status_5xx", What::Count(count::ERRORS)),
    ("median_ms", What::Time(times::ANSWER, 0)),
    ("p95_ms", What::Time(times::ANSWER, 1)),
    ("robots", What::Crowd(crowds::ROBOTS)),
    ("robot_requests", What::Count(count::ROBOT_REQUESTS)),
    ("sign_ins", What::Count(count::SIGN_INS)),
    ("sign_ins_refused", What::Count(count::SIGN_INS_REFUSED)),
    ("functions", What::Count(count::FUNCTIONS)),
    ("functions_failed", What::Count(count::FUNCTIONS_FAILED)),
    ("sql_statements", What::Count(count::SQL)),
    ("sql_failed", What::Count(count::SQL_FAILED)),
    ("sockets", What::Count(count::SOCKETS)),
    ("most_sockets", What::Count(count::MOST_SOCKETS)),
    ("seconds_up", What::Count(count::UP_SECONDS)),
];

/// What a site counted in the last `days` days, as the server of `root` has it.
///
/// # Errors
///
/// A refusal for a site that is not there, an IO failure (74) for a folder that cannot be read.
pub fn view(store: &Store, host: &str, days: u32, now: u64) -> Result<View, Failure> {
    let site = store.site(host)?;
    if !site.root().is_dir() {
        return Err(Failure::new(azdrive_cli::tools::exit::REFUSED, "no-site", format!("{host} is not a site of this server")));
    }
    let ask = Ask::last(days, azlin_metrics::tally::cell::hour_of(now));
    let dir = site.numbers_dir();
    let (book, _) = shelf::read(&dir, ask.from, ask.to).map_err(|refusal| Failure::new(74, "numbers", format!("{}: {refusal}", dir.display())))?;
    Ok(View::of(&book, &ask))
}

fn json_of(view: &View) -> String {
    let text = crate::json::pretty(&view.to_json());
    if text.len() <= MOST_JSON {
        return text;
    }
    crate::json::pretty(&view.shorter().to_json())
}

/// The table of the command line.
#[must_use]
pub fn table(view: &View) -> String {
    let mut out = format!("{:<17} {:>9} {:>9} {:>10} {:>8} {:>10}\n", "UTC", "visitors", "pages", "requests", "errors", "95 % in ms");
    let cells = |row: &Row| {
        let slow = row.times.get(&times::ANSWER).map_or_else(|| "-".to_string(), |two| format!("{:.1}", two[1] as f64 / 1000.0));
        let people = row.crowds.get(&crowds::PEOPLE).map_or_else(|| "-".to_string(), u64::to_string);
        format!("{people:>9} {:>9} {:>10} {:>8} {slow:>10}", row.get(count::PAGES), row.get(count::REQUESTS), row.get(count::ERRORS))
    };
    for (at, row) in view.all.rows.iter().enumerate() {
        let hour = view.from.saturating_add(u32::try_from(at).unwrap_or(0).saturating_mul(view.step.hours()));
        let (year, month, day) = date_of(hour);
        let start = if view.step == Span::Hour { format!("{year:04}-{month:02}-{day:02} {:02}:00", hour % 24) } else { format!("{year:04}-{month:02}-{day:02}") };
        let _ = writeln!(out, "{start:<17} {}", row.as_ref().map_or_else(|| "not counted".to_string(), &cells));
    }
    let _ = writeln!(out, "{:<17} {}", "sum of the days", cells(&view.all.total));
    for (id, title) in [(names::PATHS, "pages"), (names::REFERRERS, "came from")] {
        for best in view.names.get(&id).into_iter().flat_map(|names| names.best.iter().take(10)) {
            let _ = writeln!(out, "{title:<10} {:>9}  {}", best.surely(), best.name);
        }
    }
    if !view.missed.is_empty() {
        let _ = writeln!(out, "not in it  {}", view.missed.join(", "));
    }
    let _ = writeln!(out, "servers    {}", view.each.iter().map(|line: &Line| line.name.as_str()).collect::<Vec<_>>().join(", "));
    out
}

/// `azproxy numbers --site HOST [--days N] [--json | --csv WHAT] (--root DIR | --proxy NAME | --network NAME)`.
///
/// # Errors
///
/// A usage failure (64), the failure of the disk or of the connection.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let host = parsed.value("site").filter(|host| valid_site_name(host)).ok_or_else(|| Failure::usage("numbers: say which site: --site HOST"))?;
    let days = match parsed.value("days") {
        None => DAYS,
        Some(text) => text.parse::<u32>().ok().filter(|days| (1..=MOST_DAYS).contains(days)).ok_or_else(|| Failure::usage(format!("numbers: --days is from 1 to {MOST_DAYS}")))?,
    };
    let (view, end) = match parsed.value("root") {
        Some(root) => (view(&Store::open(Path::new(root))?, host, days, env.now)?, End::Done),
        None => {
            let (view, answers) = remote(parsed, env, host, days)?;
            env.heard.note(&answers);
            outcome::say_troubles(&answers, &mut std::io::stderr());
            (view, answers.end())
        }
    };
    let text = match (parsed.has("json"), parsed.value("csv")) {
        (true, None) => json_of(&view),
        (false, Some("rows")) => view.csv(&COLUMNS),
        (false, Some("pages")) => view.names_csv(names::PATHS, "page"),
        (false, Some("sites")) => view.names_csv(names::REFERRERS, "site"),
        (false, None) => table(&view),
        _ => return Err(Failure::usage("numbers: give --json, or --csv rows, --csv pages or --csv sites")),
    };
    say(out, &text)?;
    Ok(end.code())
}

#[cfg(feature = "install")]
fn remote(parsed: &Parsed, env: &Env, host: &str, days: u32) -> Result<(View, Answers<()>), Failure> {
    let servers = crate::relay::remote::servers_of(parsed)?.ok_or_else(|| Failure::usage("numbers: say where: --proxy NAME or --network NAME, or on the server itself --root DIR"))?;
    fetch(&crate::cli::CliSsh::of(env), &crate::cli::home_of(env)?, &servers, host, days)
}

#[cfg(not(feature = "install"))]
fn remote(_parsed: &Parsed, _env: &Env, _host: &str, _days: u32) -> Result<(View, Answers<()>), Failure> {
    Err(Failure::usage("numbers: on the server itself give --root DIR"))
}

/// The numbers of a site on all of these servers, and what each of them said. The ones whose numbers are not in it are named in it.
///
/// # Errors
///
/// A refusal for an unknown server or network; what each server said, when none gave its numbers.
#[cfg(feature = "install")]
pub fn fetch(ssh: &dyn azworkspace_core::ssh::SshTransport, home: &crate::home::Home, servers: &crate::relay::remote::Servers, host: &str, days: u32) -> Result<(View, Answers<()>), Failure> {
    let days = days.to_string();
    let of = |name: &str| {
        crate::relay::remote::shown(ssh, home, name, &["numbers", "--site", host, "--days", &days, "--json"]).then(|value| {
            let view = View::of_json(&value).ok_or_else(|| Failure::new(azdrive_cli::tools::exit::FAILED, "numbers", format!("the answer of {name} is not the one of this command: update it (azproxy update {name})")));
            outcome::of(view)
        })
    };
    let mut views = Vec::new();
    let answers = Answers::ask(&crate::relay::remote::names_of(home, servers)?, |name| {
        of(name).then(|mut view| {
            // A server that is in no signed list does not know its name.
            if let [line] = &mut view.each[..] {
                line.name = name.to_string();
            }
            views.push(view);
            outcome::Answer::Done(())
        })
    });
    let answers = outcome::somebody(answers, "numbers", "the question")?;
    let mut view = View::joined(&views).ok_or_else(|| {
        let why: Vec<String> = answers.rows().iter().filter_map(|(name, answer)| Some(format!("{name}: {}", answer.trouble()?))).collect();
        Failure::new(azdrive_cli::tools::exit::TRY_LATER, "numbers", format!("no server gave its numbers. {}", why.join("; ")))
    })?;
    view.missed.extend(answers.split().others.into_iter().map(str::to_string));
    Ok((view, answers))
}

#[cfg(test)]
#[path = "numbers_command_test.rs"]
mod tests;
