//! What the visitors of a site get after a command: each server that took the order is asked what it gives them, until it gives what the
//! command is for.
//!
//! A server that took a file or a record has it on its disk, and that is all it said. Whether visitors get it depends on the program that runs
//! there: it may not run, it may be loading the version, it may make its pages first, or it may not have the version that the record names and go
//! on with the one before. So `deploy`, `rollback` and a share say "live for everybody" only after this look.

use std::{
    thread,
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::text::hex;

use crate::{
    outcome::{Answer, Answers, Cause, Left, Reason},
    service_state::{ServiceState, Word},
    sitelist::{Listing, Runs, SiteInfo},
};

/// How long the pages of a version may take before it goes live without the rest, and how long its app may take to start.
pub const MOST_WAIT: Duration = Duration::from_secs(180);

/// How far the app of the version has to be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppIs {
    /// Visitors get answers of it.
    #[default]
    Open,
    /// It may be closed until its setup has run: the command asks about that next.
    OpenOrNotSetUp,
}

/// What the visitors of a site are to get.
#[derive(Clone, Copy, Debug, Default)]
pub struct Want<'a> {
    pub host: &'a str,
    /// Everybody gets the version with this root.
    pub everybody: Option<[u8; 32]>,
    /// Of every hundred visitors so many get the first version, and the rest the second.
    pub share: Option<(u8, [u8; 32], [u8; 32])>,
    /// The server holds this version, whether somebody gets it or not.
    pub kept: Option<[u8; 32]>,
    /// The numbers of these versions, as far as the command knows them: a server that lacks one cannot say its number.
    pub numbers: &'a [(u64, [u8; 32])],
    pub app: AppIs,
}

/// How long a server is asked again.
#[derive(Clone, Copy, Debug)]
pub struct Patience {
    /// A server that does not give it yet, or does not answer.
    pub soon: Duration,
    /// One that says that it makes the pages of the version first, or that its app is starting.
    pub ready: Duration,
    /// Between two looks.
    pub pause: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Patience { soon: Duration::from_secs(20), ready: MOST_WAIT + Duration::from_secs(20), pause: Duration::from_millis(500) }
    }
}

/// What one look at a server found.
#[derive(Debug, PartialEq, Eq)]
enum Look {
    There,
    /// The server says that it is at work on it.
    AtWork(Reason),
    /// It may still come.
    Waits(Reason),
    /// It does not work now, and the server tries again by itself.
    Fails(Reason),
    /// It does not come by itself.
    Never(Reason),
    /// The server does not say it, however often it is asked.
    Unsaid(Reason),
}

/// The words for the version with the root `root`.
fn name_of(row: &SiteInfo, want: &Want<'_>, root: &[u8; 32]) -> String {
    let digits = hex(root);
    let told = want.numbers.iter().find(|(_, have)| have == root).map(|(version, _)| *version);
    let of_rollout = row.rollout.iter().flat_map(|rollout| [(rollout.new_version, Some(&rollout.new_root)), (rollout.old_version, rollout.old_root.as_ref())]);
    let of_rollout = of_rollout.filter_map(|(version, root)| Some((version?, root?.as_str())));
    let named = row.live.iter().chain(&row.staged).chain(&row.older).map(|one| (one.version, one.root.as_str())).chain(of_rollout);
    let given = row.monitor.gives.gives().into_iter().flat_map(|gives| gives.live.iter().chain(&gives.next)).find(|(_, have)| have == root).map(|(version, _)| *version);
    told.or(given).or_else(|| named.into_iter().find(|(_, have)| *have == digits).map(|(version, _)| version)).map_or_else(|| format!("the version {}", &digits[..12]), |version| format!("v{version}"))
}

/// What the app of the version that the server gives says. A site without one, and one whose app runs on another server, has no state here.
fn look_at_app(row: &SiteInfo, want: &Want<'_>, live: Option<u64>) -> Look {
    let Some(app) = row.services.app.as_ref().filter(|app| want.share.is_some() || live == Some(app.version)) else { return Look::There };
    match app.word {
        Word::Ready => Look::There,
        Word::Starting => Look::AtWork(Reason::new(Cause::AppStarts, format!("not live yet: its app is starting; {}", app.said()))),
        Word::NoSecret => lacks_a_secret(app),
        Word::Failed => Look::Fails(Reason::new(Cause::AppDown, format!("not live yet: its app does not answer: {}", app.said()))),
        Word::Unset | Word::NotSaid => match want.app {
            AppIs::OpenOrNotSetUp => Look::There,
            AppIs::Open => Look::Never(Reason::new(Cause::NotSetUp, format!("not live yet: the site is closed until it is set up: {}", app.said()))),
        },
    }
}

fn lacks_a_secret(app: &ServiceState) -> Look {
    Look::Never(Reason::new(Cause::SecretUnset(app.unset_secrets()), format!("not live yet: {}", app.said())))
}

fn look_at(row: Option<&SiteInfo>, want: &Want<'_>) -> Look {
    let Some(row) = row else { return Look::Never(Reason::new(Cause::NoSite, format!("this server has no site {}", want.host))) };
    let needed = want.kept.iter().chain(&want.everybody).chain(want.share.iter().flat_map(|(_, new, old)| [new, old]));
    let missing: Vec<String> = needed.filter(|root| !row.holds(root)).map(|root| name_of(row, want, root)).collect();
    if want.everybody.is_none() && want.share.is_none() {
        return if missing.is_empty() { Look::There } else { Look::Never(Reason::new(Cause::VersionMissing, format!("{} is not on this server", missing.join(", ")))) };
    }
    let gives = match &row.monitor.gives {
        Runs::Gives(gives) => gives,
        // One that starts again (new settings, an update) is back within seconds.
        Runs::NoServer => return Look::Fails(Reason::new(Cause::NoServer, "azproxy does not run there, so nobody gets anything from this server until it is started")),
        Runs::NotSaid if missing.is_empty() => return Look::Unsaid(Reason::new(Cause::NotSeen, "it took the order, and its azproxy is too old to say what visitors get (azproxy update)")),
        Runs::NotSaid => return Look::Never(Reason::new(Cause::VersionMissing, format!("{} is not on this server", missing.join(", ")))),
    };
    let live = gives.live.as_ref().map(|(_, root)| root);
    let fits = match (&want.everybody, &want.share) {
        (Some(root), _) => live == Some(root) && gives.share.is_none(),
        (None, share) => gives.share == *share,
    };
    if fits && missing.is_empty() {
        return look_at_app(row, want, gives.live.as_ref().map(|(version, _)| *version));
    }
    let now = live.map_or_else(|| "nothing".to_string(), |root| name_of(row, want, root));
    if !missing.is_empty() {
        return Look::Never(Reason::new(Cause::VersionMissing, format!("{} is not on this server, so it goes on with {now}", missing.join(", "))));
    }
    // The server says itself what comes next. That counts before what its list lets one think.
    if let (Some((version, next)), Some(root)) = (&gives.next, &want.everybody) {
        if next == root {
            if let Some(app) = row.services.app.as_ref().filter(|app| app.version == *version && app.word == Word::NoSecret) {
                return lacks_a_secret(app);
            }
            return Look::AtWork(Reason::new(Cause::Preparing, format!("it makes {} ready and goes live with it then; until then visitors get {now}", name_of(row, want, root))));
        }
    }
    let waits_for_a_share = |root: &[u8; 32]| row.mode == "staged" && row.rollout.is_none() && row.staged.iter().any(|one| one.root == hex(root));
    if let Some(root) = want.everybody.as_ref().filter(|root| waits_for_a_share(root)) {
        return Look::Never(Reason::new(Cause::NotYet, format!("the site is in the mode staged there, so {} waits for a share and visitors get {now} (azproxy deploy --percent 100 --site {})", name_of(row, want, root), want.host)));
    }
    Look::Waits(Reason::new(Cause::NotYet, format!("it took the order and still gives {now}")))
}

/// Looks at every server that did what `answers` is about until it gives its visitors what `want` says, and puts what is left into its row. `ask`
/// gives the site of the servers that it is told.
pub fn settle(answers: Answers<()>, want: &Want<'_>, patience: &Patience, ask: &mut dyn FnMut(&[String]) -> Result<Listing, Failure>) -> Answers<()> {
    let began = Instant::now();
    let mut waiting: Vec<String> = Vec::new();
    for (server, answer) in answers.rows() {
        match answer {
            Answer::Done(()) | Answer::Partly { .. } => waiting.push(server.clone()),
            Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => {}
        }
    }
    let mut found: Vec<(String, Answer<()>)> = Vec::new();
    while !waiting.is_empty() {
        let listing = ask(&waiting);
        let mut most = patience.soon;
        let mut late: Vec<(String, Answer<()>)> = Vec::new();
        for server in waiting.drain(..) {
            let row = match &listing {
                Ok(listing) => listing.proxies.iter().find(|one| one.proxy == server).map_or_else(|| Err("it is not in the list".to_string()), |one| one.sites.as_ref().map_err(Clone::clone)),
                Err(failure) => Err(failure.message.clone()),
            };
            match row.map(|sites| look_at(sites.iter().find(|info| info.host == want.host), want)) {
                Ok(Look::There) => found.push((server, Answer::Done(()))),
                Ok(Look::Never(reason)) => found.push((server, Answer::Partly { did: (), left: vec![Left::Undone(reason)] })),
                Ok(Look::Unsaid(reason)) => found.push((server, Answer::Partly { did: (), left: vec![Left::Open(reason)] })),
                Ok(Look::Waits(reason)) => late.push((server, Answer::Partly { did: (), left: vec![Left::Open(reason)] })),
                Ok(Look::Fails(reason)) => late.push((server, Answer::Partly { did: (), left: vec![Left::Undone(reason)] })),
                Ok(Look::AtWork(reason)) => {
                    most = patience.ready;
                    late.push((server, Answer::Partly { did: (), left: vec![Left::Open(reason)] }));
                }
                // It took the order. What it gives now nobody knows.
                Err(why) => late.push((server, Answer::Partly { did: (), left: vec![Left::Open(Reason::new(Cause::NotSeen, format!("it took the order and did not say what visitors get: {why}")))] })),
            }
        }
        if began.elapsed() >= most {
            found.append(&mut late);
        } else {
            waiting = late.into_iter().map(|(server, _)| server).collect();
        }
        if !waiting.is_empty() {
            thread::sleep(patience.pause);
        }
    }
    answers.then(|server, ()| found.iter().find(|(name, _)| name == server).map_or_else(|| Answer::NotKnown(Reason::new(Cause::NotSeen, "it was not asked what visitors get")), |(_, answer)| answer.clone()))
}

/// The rows of `first`, each with what `second`, the next step for the same servers, gave.
pub fn joined(first: Answers<()>, second: &Answers<()>) -> Answers<()> {
    first.then(|server, ()| second.rows().iter().find(|(name, _)| name == server).map_or_else(|| Answer::NotAsked(Reason::new(Cause::NotForIt, "the next step was not for this server")), |(_, answer)| answer.clone()))
}

/// What is said when not every server does it: a line with those that do, and a line for each other one with the reason.
#[must_use]
pub fn words_of(host: &str, answers: &Answers<()>) -> String {
    let done: Vec<&str> = answers.split().done.into_iter().map(|(server, ())| server).collect();
    let mut text = if done.is_empty() { format!("{host}: not done\n") } else { format!("{host}: done on {}, and not on every server\n", done.join(", ")) };
    for (server, answer) in answers.rows() {
        if let Some(trouble) = answer.trouble() {
            text.push_str(&format!("  {server}: {trouble}\n"));
        }
    }
    text
}

/// What is said beside a version that is live: the servers that do not hold the next one back, each with the reason. Nothing when all of them do.
#[must_use]
pub fn not_held_back(host: &str, staged: &Answers<()>) -> String {
    let rows: String = staged.rows().iter().filter_map(|(server, answer)| Some(format!("  {server}: {}\n", answer.trouble()?))).collect();
    if rows.is_empty() { rows } else { format!("{host}: the next version goes live at once on some servers:\n{rows}") }
}

/// The secrets that keep the app of the version from its visitors, on any of the servers.
#[must_use]
pub fn unset_secrets(answers: &Answers<()>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for reason in reasons_of(answers) {
        if let Cause::SecretUnset(unset) = &reason.why {
            names.extend(unset.iter().filter(|name| !names.contains(name)).cloned().collect::<Vec<_>>());
        }
    }
    names
}

/// What is left on the servers that did a part.
fn reasons_of(answers: &Answers<()>) -> impl Iterator<Item = &Reason> {
    answers.rows().iter().flat_map(|(_, answer)| match answer {
        Answer::Partly { left, .. } => left.iter().map(Left::reason).collect(),
        Answer::Done(()) | Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => Vec::new(),
    })
}

/// Whether every server gives the version, and at most its app is not there yet.
#[must_use]
pub fn is_out(answers: &Answers<()>) -> bool {
    let of_the_app = |reason: &Reason| matches!(reason.why, Cause::SecretUnset(_) | Cause::AppStarts | Cause::AppDown | Cause::NotSetUp);
    answers.rows().iter().all(|(_, answer)| matches!(answer, Answer::Done(()) | Answer::Partly { .. })) && reasons_of(answers).all(of_the_app)
}

/// The status of a site that is only in a folder of this computer where no server runs: it is in place, and nobody gets it yet.
#[must_use]
pub fn only_in_a_folder(host: &str, root: &str) -> String {
    format!("{host}: it is in place in {root}, and no server runs there now: visitors get it when one is started\n")
}

#[cfg(test)]
#[path = "shows_test.rs"]
mod tests;
