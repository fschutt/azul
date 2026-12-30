//! The CI jobs tab of the Runners section, drawn: the buttons that open a repository or a file, the workflows on the left, and beside them the
//! jobs of the open one, each with the place where it runs and its steps. On a phone the workflows are the page, and an open one takes its
//! place with a way back.
//!
//! Every name comes from a file that a person opened, so it is shown as text and never read as anything else.

use azci::workflows_view::{reached, Answer, Approving, Ask, Callers, Cause, FileRow, Flow, HasFile, Holds, How, JobRow, Left, NotOpened, Os, Place, Proposal, Reached, Read, Results, Start, Waits, Ways, Why};
use azul::prelude::*;
use azul_appkit::{
    commands::{Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{checks::Level, words::Words};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_ci::{self, Allowing, Check, CiAct, Last, NoStart, Run, Shown},
    ws_commands::{again, page_bar},
    ws_groups_ui::PICKED,
    ws_look::{self, button, card, code, controls, dot, frame_page, grey_dot, heading, muted, plain, pressable, say},
    ws_runners_ui::switch,
    Manager,
};

const ROW: &str = "gap: 10px; align-items: center; padding: 7px 10px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;";
/// The page that says how azci is installed on this computer.
const INSTALL_PAGE: &str = "https://azlin.io/ci/docs/install";
const ONE_LINE: &str = "white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0px;";

fn act(a: CiAct) -> Act {
    Act::Ci(a)
}

fn quiet(text: &str) -> Dom {
    pieces::block("font-size: 12px; opacity: 0.75; flex-shrink: 0;", pieces::text(text))
}

/// A bold line and a quiet one under it.
fn lines(title: &str, below: Dom) -> Dom {
    pieces::column("gap: 1px; flex-grow: 1; min-width: 0px;", vec![pieces::block(&format!("font-weight: bold; font-size: 13px; {ONE_LINE}"), pieces::text(title)), below])
}

fn below(text: &str) -> Dom {
    pieces::block(&format!("font-size: 12px; opacity: 0.75; {ONE_LINE}"), pieces::text(text))
}

/// What starts a workflow, in words. An event that has none is shown under the name that GitHub gives it.
fn start_name(start: &Start) -> String {
    match start {
        Start::Push => t("azworkspace-ci-start-push-label"),
        Start::PullRequest => t("azworkspace-ci-start-pull-request-label"),
        Start::Schedule => t("azworkspace-ci-start-schedule-label"),
        Start::ByHand => t("azworkspace-ci-start-by-hand-label"),
        Start::Called => t("azworkspace-ci-start-called-label"),
        Start::Event(name) => name.clone(),
    }
}

/// `ci.yml · Push, Pull request`
fn file_line(file: &str, flow: &Flow) -> String {
    let starts: Vec<String> = flow.starts.iter().map(start_name).collect();
    if starts.is_empty() { file.to_string() } else { format!("{file} · {}", starts.join(", ")) }
}

fn system(os: Os) -> String {
    match os {
        Os::Linux => "Linux".to_string(),
        Os::Mac => "macOS".to_string(),
        Os::Windows => "Windows".to_string(),
        Os::Unknown => t("azworkspace-ci-system-unknown"),
    }
}

fn needs(name: &str) -> Words {
    Words::new("azworkspace-ci-why-needs").arg("name", name)
}

fn cause_words(cause: &Cause) -> Words {
    match cause {
        Cause::System(os) => needs(&system(*os)),
        Cause::Native(program) => needs(program),
        Cause::NoTool(program) => Words::new("azworkspace-ci-why-no-tool").arg("name", program),
        Cause::MadeUp => Words::new("azworkspace-ci-why-made-up"),
        Cause::Target(name) => Words::new("azworkspace-ci-why-target").arg("name", name),
        Cause::GitPackage { package, repository } => Words::new("azworkspace-ci-why-git-package").arg("name", package).arg("repository", repository),
        Cause::FromJob { program, maker } => Words::new("azworkspace-ci-why-from-job").arg("name", program).arg("job", maker),
        Cause::Container => Words::new("azworkspace-ci-why-container"),
        Cause::Services => Words::new("azworkspace-ci-why-services"),
        Cause::NotRead(file) => Words::new("azworkspace-ci-why-not-read").arg("name", file),
        Cause::Packages(names) => Words::new("azworkspace-ci-why-packages").arg("names", names.join(", ")),
        Cause::Secret(name) => Words::new("azworkspace-ci-why-secret").arg("name", name),
        Cause::Context(name) => Words::new("azworkspace-ci-why-context").arg("name", name),
        Cause::Network(program) => Words::new("azworkspace-ci-why-network").arg("name", program),
        Cause::Closed { program, hosts } => Words::new("azworkspace-ci-why-closed").arg("name", program).arg("hosts", hosts),
        Cause::Artifact(name) => Words::new("azworkspace-ci-why-artifact").arg("name", name),
        Cause::Output(name) => Words::new("azworkspace-ci-why-output").arg("name", name),
    }
}

fn why_text(why: &Why) -> String {
    match why {
        Why::Needs(cause) => say(&cause_words(cause)),
        Why::Said(text) => text.clone(),
    }
}

/// The mark and the words of a place.
fn place_line(place: &Place) -> (Dom, String) {
    match place {
        Place::Here => (dot(Level::Ok), t("azworkspace-ci-here-label")),
        Place::Part(steps) => (dot(Level::Ok), t_args("azworkspace-ci-part-label", &[("steps", Arg::from(steps.join(", ")))])),
        Place::OwnMachine(why) => (dot(Level::Warn), t_args("azworkspace-ci-own-machine-label", &[("why", Arg::from(why_text(why)))])),
        Place::NoEngine => (grey_dot(), t("azworkspace-ci-no-engine-label")),
        Place::NotKnown(why) => (grey_dot(), t_args("azworkspace-ci-not-known-label", &[("why", Arg::from(why_text(why)))])),
        Place::Nowhere(why) => (dot(Level::Fail), t_args("azworkspace-ci-nowhere-label", &[("why", Arg::from(why_text(why)))])),
        Place::LeftOut(Left::Condition) => (grey_dot(), t("azworkspace-ci-left-condition-label")),
        Place::LeftOut(Left::Needs(job)) => (grey_dot(), t_args("azworkspace-ci-left-needs-label", &[("job", Arg::from(job.as_str()))])),
    }
}

/// Why nothing was opened.
fn not_opened(why: &NotOpened) -> String {
    match why {
        NotOpened::Gone => t("azworkspace-ci-gone-label"),
        NotOpened::NoAccess => t("azworkspace-ci-no-access-label"),
        NotOpened::NoWorkflows => t("azworkspace-ci-none-label"),
        NotOpened::OtherFile => t("azworkspace-ci-other-file-label"),
        NotOpened::Failed(why) => t_args("azworkspace-ci-open-failed", &[("why", Arg::from(why.as_str()))]),
    }
}

/// The last part of a path: what a person knows it by.
fn short_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// A workflow of the list. One that cannot be read says why, in as many lines as that takes.
fn flow_row(app: &RefAny, file: &FileRow, index: usize, picked: bool) -> Dom {
    let id = format!("workspace-ci-flow-{index}");
    match &file.read {
        Read::Flow(flow) => {
            let count = whole(flow.jobs.len() + flow.more_jobs);
            let cells = vec![lines(&flow.name, below(&file_line(&file.file, flow))), quiet(&t_args("azworkspace-ci-job-count", &[("count", Arg::from(count))]))];
            let inside = pieces::flex_row(&format!("{ROW} {}", if picked { PICKED } else { "" }), cells);
            pressable(app, inside, &flow.name, act(CiAct::OpenFlow(file.path.clone()))).with_id(id)
        }
        Read::Broken(why) => {
            let why = pieces::block("font-size: 12px; min-width: 0px; word-break: break-word;", pieces::text(t_args("azworkspace-ci-broken-label", &[("why", Arg::from(why.as_str()))])));
            pieces::flex_row(ROW, vec![dot(Level::Fail), lines(&file.file, why)]).with_id(id)
        }
    }
}

/// How many more there are than the ones that are shown.
fn more(count: usize) -> Option<Dom> {
    (count > 0).then(|| muted(&t_args("azworkspace-ci-more-label", &[("count", Arg::from(whole(count)))])))
}

fn whole(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// The steps of a job, numbered.
fn steps(job: &JobRow) -> Dom {
    let row = |(at, step): (usize, &String)| {
        let number = pieces::block("font-size: 12px; opacity: 0.6; width: 20px; flex-shrink: 0; text-align: right;", pieces::text(format!("{}", at + 1)));
        pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![number, pieces::block(&format!("font-size: 12px; {ONE_LINE}"), pieces::text(step.as_str()))])
    };
    let rows = job.steps.iter().enumerate().map(row).chain(more(job.more_steps)).collect();
    pieces::column("gap: 3px; padding: 4px 10px 8px 18px; min-width: 0px;", rows).with_id("workspace-ci-steps")
}

/// A job: where it runs, what it waits for, and its steps when it is open.
fn job_row(app: &RefAny, job: &JobRow, index: usize, check: &Check, is_open: bool) -> Dom {
    let place = match check {
        Check::Placed(places) => places.get(&job.key),
        Check::Going | Check::Broken | Check::Failed(_) => None,
    };
    let (mark, said) = place.map_or_else(|| (grey_dot(), String::new()), place_line);
    let name = if job.times > 1 { format!("{} × {}", job.name, job.times) } else { job.name.clone() };
    let title = pieces::block(&format!("font-weight: bold; font-size: 13px; {ONE_LINE}"), pieces::text(name.as_str()));
    let mut texts = vec![title];
    if !said.is_empty() {
        texts.push(pieces::block("font-size: 12px; min-width: 0px; word-break: break-word;", pieces::text(said)));
    }
    if !job.after.is_empty() {
        texts.push(below(&t_args("azworkspace-ci-after-label", &[("jobs", Arg::from(job.after.join(", ")))])));
    }
    let count = whole(job.steps.len() + job.more_steps);
    let cells = vec![mark, pieces::column("gap: 1px; flex-grow: 1; min-width: 0px;", texts), quiet(&t_args("azworkspace-ci-step-count", &[("count", Arg::from(count))]))];
    let head = pressable(app, pieces::flex_row(&format!("{ROW} {}", if is_open { PICKED } else { "" }), cells), &name, act(CiAct::Job(job.key.clone()))).with_id(format!("workspace-ci-job-{index}"));
    let mut parts = vec![head];
    if is_open {
        parts.push(steps(job));
    }
    pieces::column("gap: 4px; min-width: 0px;", parts)
}

/// The button that runs the open workflow, or the one that leads to azci. While azci.json waits, "Allow" is the button of the page.
fn run_button(app: &RefAny, run: &Run, approving: &Approving) -> Option<Dom> {
    match run {
        Run::NotKnown => None,
        Run::NotInstalled => Some(button(app, "azworkspace-ci-install-button", "workspace-ci-install", Act::OpenUrl(INSTALL_PAGE.to_string()))),
        Run::Ready | Run::CouldNotStart(_) if matches!(approving, Approving::Waits(_)) => Some(button(app, "azworkspace-ci-run-button", "workspace-ci-run", act(CiAct::Run))),
        Run::Ready | Run::CouldNotStart(_) => Some(ws_look::primary(app, "azworkspace-ci-run-button", "workspace-ci-run", act(CiAct::Run))),
        Run::Starting => Some(ws_look::idle_button(app, "azworkspace-ci-run-button", "workspace-ci-run", act(CiAct::Run), "azworkspace-ci-starting-label")),
    }
}

/// How the start of the open workflow stands.
fn run_line(run: &Run) -> Option<Dom> {
    let text = match run {
        Run::NotKnown | Run::NotInstalled | Run::Ready => return None,
        Run::Starting => t("azworkspace-ci-starting-label"),
        Run::CouldNotStart(NoStart::NoRepository) => t("azworkspace-ci-no-repository-label"),
        Run::CouldNotStart(NoStart::Said(why)) => t_args("azworkspace-ci-not-started", &[("why", Arg::from(why.as_str()))]),
    };
    Some(plain(&text).with_id("workspace-ci-run-line"))
}

/// The open workflow: its name, how the look at it stands, and its jobs in the order in which they run.
fn detail(app: &RefAny, file: &FileRow, open: &ws_ci::Flow, approving: &Approving) -> Dom {
    let mut children = Vec::new();
    match &file.read {
        Read::Flow(flow) => {
            let mut head = vec![pieces::column("gap: 2px; flex-grow: 1; min-width: 0px;", vec![heading(&flow.name), muted(&file_line(&file.file, flow))])];
            head.extend(run_button(app, &open.run, approving));
            children.push(pieces::flex_row("gap: 12px; align-items: center; min-width: 0px;", head));
            children.extend(run_line(&open.run));
            match &open.check {
                Check::Going => children.push(muted(&t("azworkspace-ci-checking-label")).with_id("workspace-ci-checking")),
                Check::Failed(why) => children.push(plain(&t_args("azworkspace-ci-check-failed", &[("why", Arg::from(why.as_str()))])).with_id("workspace-ci-check-failed")),
                Check::Placed(_) | Check::Broken => {}
            }
            let rows: Vec<Dom> = flow.jobs.iter().enumerate().map(|(i, job)| job_row(app, job, i, &open.check, open.job.as_ref() == Some(&job.key))).collect();
            children.push(pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-ci-jobs"));
            children.extend(more(flow.more_jobs));
        }
        Read::Broken(why) => {
            children.push(heading(&file.file));
            children.push(plain(&t_args("azworkspace-ci-broken-label", &[("why", Arg::from(why.as_str()))])).with_id("workspace-ci-broken"));
        }
    }
    pieces::column("gap: 12px; flex-grow: 1; flex-basis: 0px; min-width: 0px;", children).with_id("workspace-ci-detail")
}

/// What was opened last: a press opens it again.
fn last(app: &RefAny, ui: &ws_ci::CiUi) -> Option<Dom> {
    let Last::Known(paths) = &ui.last else { return None };
    if paths.is_empty() {
        return None;
    }
    let row = |(index, path): (usize, &std::path::PathBuf)| {
        let name = short_name(path);
        let inside = pieces::flex_row(ROW, vec![lines(&name, below(&path.display().to_string()))]);
        pressable(app, inside, &name, act(CiAct::Open(path.clone()))).with_id(format!("workspace-ci-last-{index}"))
    };
    let mut children = vec![heading(&t("azworkspace-ci-last-heading"))];
    children.extend(paths.iter().enumerate().map(row));
    Some(card("workspace-ci-last", children))
}

/// The buttons over the page.
fn buttons(app: &RefAny, ui: &ws_ci::CiUi) -> Dom {
    let repository = Command::new("workspace-ci-open-repository", "azworkspace-ci-open-repository-button", "folder_open", act(CiAct::PickFolder));
    let file = Command::new("workspace-ci-open-file", "azworkspace-ci-open-file-button", "description", act(CiAct::PickFile));
    let reload = || again("workspace-ci-again", "azworkspace-ci-again-button", act(CiAct::Again));
    let close = || Command::new("workspace-ci-close", "azworkspace-ci-close-button", "close", act(CiAct::Close));
    let list = Commands::of("workspace-ci", t("azworkspace-view-ci-jobs"));
    // while a repository is open its workflows are the page, and another one is opened from the menu
    let list = match ui.shown {
        Shown::Nothing => list.main(repository).with(file),
        Shown::Not(..) => list.main(repository).with(file).sign(reload()).with(close()),
        Shown::Opening(_) => list.with(repository).with(file).with(close()),
        Shown::Repository { .. } | Shown::File(_) => list.sign(reload()).with(repository).with(file).with(close()),
    };
    page_bar(app, &list)
}

/// The workflows of a repository and the open one.
fn repository(ws: &Ws, app: &RefAny, files: &[FileRow], more_files: usize) -> Dom {
    let open = ws.ci_ui.open();
    // a phone shows the list, or the workflow that was picked from it
    if ws.phone {
        if let Some((file, flow)) = open {
            let back = controls(vec![button(app, "azworkspace-ci-back-button", "workspace-ci-back", act(CiAct::CloseFlow))]);
            return pieces::column("gap: 12px; min-width: 0px;", vec![back, detail(app, file, flow, &ws.ci_ui.approving)]);
        }
    }
    let rows: Vec<Dom> = files.iter().enumerate().map(|(i, file)| flow_row(app, file, i, open.is_some_and(|(row, _)| row.path == file.path))).chain(more(more_files)).collect();
    let width = if ws.phone { "" } else { "width: 320px; flex-shrink: 0;" };
    let list = pieces::column(&format!("gap: 6px; min-width: 0px; {width}"), rows).with_id("workspace-ci-flows");
    if ws.phone {
        return list;
    }
    let mut columns = vec![list];
    columns.extend(open.map(|(file, flow)| detail(app, file, flow, &ws.ci_ui.approving)));
    pieces::flex_row("gap: 16px; align-items: flex-start; min-width: 0px;", columns)
}

/// The switch for the results of new commits at the server of the open repository.
fn results(app: &RefAny, results: &Results) -> Option<Dom> {
    match results {
        Results::NoServer => None,
        Results::At { host, switch: now } => {
            let words = t_args("azworkspace-ci-results-label", &[("host", Arg::from(host.as_str()))]);
            Some(switch(app, "workspace-ci-results", &words, now.is_on(), act(CiAct::Results(now.other())), true))
        }
        Results::NotRead(why) => Some(plain(&t_args("azworkspace-ci-results-not-read", &[("why", Arg::from(why.as_str()))])).with_id("workspace-ci-results-not-read")),
    }
}

/// The hosts that some jobs of a workflow reach, or the commands that a person starts by hand.
fn reach_words(line: &Reached) -> Words {
    let from = match &line.callers {
        Callers::Jobs { file, jobs } => say(&Words::new("azworkspace-ci-from-jobs").arg("jobs", jobs.join(", ")).arg("file", file)),
        Callers::Commands => t("azworkspace-ci-from-commands"),
    };
    let list = |hosts: &std::collections::BTreeSet<String>| hosts.iter().cloned().collect::<Vec<_>>().join(", ");
    match &line.ways {
        Ways::Any => Words::new("azworkspace-ci-ask-open").arg("from", from),
        Ways::Hosts(hosts) => Words::new("azworkspace-ci-ask-host").arg("hosts", list(hosts)).arg("from", from),
        Ways::Classical(hosts) => Words::new("azworkspace-ci-ask-host-classical").arg("hosts", list(hosts)).arg("from", from),
    }
}

/// The lines of azci.json that open something, in words: the hosts, each line with the jobs that reach them, then the rest.
fn lines_of(asks: &std::collections::BTreeSet<Ask>) -> Vec<Words> {
    reached(asks).iter().map(reach_words).chain(asks.iter().filter_map(ask_words)).collect()
}

/// A line of azci.json that opens something else than a host, in words.
fn ask_words(ask: &Ask) -> Option<Words> {
    // free text of the file is quoted: it cannot pass for words of the window
    let beside = |text: &str, more: &Option<String>| more.as_ref().map_or_else(|| text.to_string(), |more| format!("{text} ({more:?})"));
    Some(match ask {
        Ask::Open { .. } | Ask::Allow { .. } => return None,
        Ask::Redirect { from, to } => Words::new("azworkspace-ci-ask-redirect").arg("from", from).arg("to", to.to_string()),
        Ask::Github(Answer::Local) => Words::new("azworkspace-ci-ask-github-here"),
        Ask::Github(Answer::GitHub) => Words::new("azworkspace-ci-ask-github"),
        Ask::MayGo { secret, host } => Words::new("azworkspace-ci-ask-secret-to").arg("name", secret).arg("host", host),
        Ask::From { secret, store, name } => Words::new("azworkspace-ci-ask-secret-from").arg("name", secret).arg("store", format!("{store:?}")).arg("other", name),
        Ask::InJob(secret) => Words::new("azworkspace-ci-ask-secret-in-job").arg("name", secret),
        Ask::Deploy(to) => {
            let words = Words::new(match to.how {
                How::Preview => "azworkspace-ci-ask-pages-preview",
                How::Ask => "azworkspace-ci-ask-pages-ask",
                How::Live => "azworkspace-ci-ask-pages-live",
            });
            words.arg("site", beside(&to.site, &to.network)).arg("name", &to.secret)
        }
        Ask::Branch(name) => Words::new("azworkspace-ci-ask-branch").arg("name", name),
        Ask::Native(limits) => Words::new("azworkspace-ci-ask-native")
            .arg("cpus", limits.cpus.to_string())
            .arg("memory", (limits.memory >> 10).to_string())
            .arg("disk", (limits.disk >> 10).to_string())
            .arg("minutes", limits.minutes.to_string()),
        Ask::Environment(name) => Words::new("azworkspace-ci-ask-environment").arg("name", name),
        Ask::CommitStatus => Words::new("azworkspace-ci-ask-results"),
        Ask::Without { step, job, .. } => Words::new("azworkspace-ci-ask-without").arg("step", beside(&format!("{step:?}"), job)),
    })
}

/// What is asked: about a repository that nobody has added, about one new host by its name, else about the number of the lines.
fn question(proposal: &Proposal) -> String {
    let count = lines_of(&proposal.new).len() + proposal.freed.len() + usize::from(proposal.main_was.is_some());
    // the one host, whichever jobs reach it
    let host = match &reached(&proposal.new)[..] {
        [Reached { ways: Ways::Hosts(hosts) | Ways::Classical(hosts), .. }] if count == 1 && hosts.len() == 1 => hosts.first().cloned(),
        _ => None,
    };
    match (proposal.waits(), host) {
        (Waits::New, _) => t("azworkspace-ci-allow-first-heading"),
        (Waits::More | Waits::No, Some(host)) => t_args("azworkspace-ci-allow-host-heading", &[("host", Arg::from(host.as_str()))]),
        (Waits::More | Waits::No, None) => t_args("azworkspace-ci-allow-more-heading", &[("count", Arg::from(whole(count)))]),
    }
}

/// What the azci.json of the main branch opens and nobody has allowed, with the button that allows it.
fn allow(app: &RefAny, ui: &ws_ci::CiUi) -> Option<Dom> {
    let proposal = match &ui.approving {
        Approving::Nothing => return None,
        Approving::NotKnown(why) => return Some(plain(&t_args("azworkspace-ci-allow-not-known", &[("why", Arg::from(why.as_str()))])).with_id("workspace-ci-allow-not-known")),
        Approving::Waits(proposal) => proposal,
    };
    let label = "azworkspace-ci-allow-button";
    let id = "workspace-ci-allow-button";
    let allow = match ui.allowing {
        Allowing::Going => ws_look::idle_button(app, label, id, act(CiAct::Allow), "azworkspace-ci-allowing-label"),
        Allowing::Not | Allowing::Failed(_) => ws_look::primary(app, label, id, act(CiAct::Allow)),
    };
    let mut children = asked(proposal);
    children.push(controls(vec![allow]));
    children.extend(match &ui.allowing {
        Allowing::Not | Allowing::Going => None,
        Allowing::Failed(why) => Some(plain(&t_args("azworkspace-ci-allow-failed", &[("why", Arg::from(why.as_str()))])).with_id("workspace-ci-allow-failed")),
    });
    Some(card("workspace-ci-allow", children))
}

/// What a repository opens, line by line, with the branch and the commit that it is of.
pub(crate) fn asked(proposal: &Proposal) -> Vec<Dom> {
    let mut lines = vec![t_args("azworkspace-ci-allow-main-label", &[("name", Arg::from(proposal.main.as_str()))])];
    lines.extend(proposal.main_was.as_ref().map(|was| t_args("azworkspace-ci-allow-main-was-label", &[("name", Arg::from(was.as_str()))])));
    lines.extend(proposal.changed.as_ref().map(|(commit, who)| t_args("azworkspace-ci-allow-commit-label", &[("commit", Arg::from(commit.as_str())), ("name", Arg::from(who.as_str()))])));
    lines.extend(proposal.not_asked.as_ref().map(|why| t_args("azworkspace-ci-allow-not-asked-label", &[("why", Arg::from(why.as_str()))])));
    lines.push(t(match proposal.holds {
        Holds::Here => "azworkspace-ci-allow-here-label",
        Holds::Network => "azworkspace-ci-allow-network-label",
    }));
    let mut asks: Vec<String> = lines_of(&proposal.new).iter().map(say).collect();
    asks.extend(proposal.freed.iter().map(|name| t_args("azworkspace-ci-ask-freed", &[("name", Arg::from(name.as_str()))])));
    if proposal.has_file() == HasFile::No {
        asks.push(t("azworkspace-ci-ask-no-file"));
    }
    let row = |text: String| pieces::block("font-size: 13px; min-width: 0px; word-break: break-word;", pieces::text(text));
    vec![
        heading(&question(proposal)),
        pieces::column("gap: 4px; min-width: 0px;", asks.into_iter().map(row).collect()).with_id("workspace-ci-allow-lines"),
        pieces::column("gap: 1px; min-width: 0px;", lines.iter().map(|line| muted(line)).collect()),
    ]
}

/// The page of the CI jobs tab.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let ui = &ws.ci_ui;
    let mut children = vec![buttons(app, ui)];
    if let Some(path) = ui.root() {
        children.push(pieces::column("gap: 2px; min-width: 0px;", vec![heading(&short_name(path)), code(&path.display().to_string())]).with_id("workspace-ci-root"));
    }
    match &ui.shown {
        Shown::Nothing => children.extend(last(app, ui)),
        Shown::Opening(_) => children.push(muted(&t("azworkspace-ci-reading-label")).with_id("workspace-ci-reading")),
        Shown::Repository { files, more_files, .. } => {
            children.extend(allow(app, ui));
            children.extend(results(app, &ui.results));
            children.push(repository(ws, app, files, *more_files));
        }
        Shown::File(_) => children.extend(ui.open().map(|(file, flow)| detail(app, file, flow, &ui.approving))),
        Shown::Not(_, why) => {
            children.push(plain(&not_opened(why)).with_id("workspace-ci-not-opened"));
            children.extend(last(app, ui));
        }
    }
    frame_page("workspace-page-ci-jobs", children)
}

#[cfg(test)]
#[path = "ws_ci_ui_test.rs"]
mod ws_ci_ui_test;
