//! The pages of a workflow (`azci run ci:push --pages-to NETWORK[/HOST]`): the folder that `actions/upload-pages-artifact` takes is an
//! artifact of the run like any other, and where `actions/deploy-pages` would hand it to GitHub, azci hands it to `azproxy deploy`, which
//! packs it for the servers of the network and puts it on each of them with the keys that azproxy holds. Without `--pages-to` a job that
//! deploys pages runs without that step, as every job that publishes.
//!
//! `pages.deploy` of azci.json names a site and the secret with its deploy key instead. `azproxy deploy` signs with it on this machine, after the
//! jobs: none of them gets the key.
//!
//! The `azproxy.json` of the project goes with the pages (`ci_handover.rs`).
//!
//! The deploy comes after the last job of the run, once, and only when every job that it waits for passed and its `if:` is known to be
//! true. A deploy that was asked for and did not happen makes the run red.

use std::{
    path::Path,
    time::Duration,
};

use azlin_run_program::{End, Env, Input, Program, Run, Time, Zeroizing, NETWORK, SYSTEM};
use serde_json::Value;

use crate::{
    azci_json::How,
    ci_handover::{self, Files, Uploaded},
    ci_run::{art_of, Done, Entry, Final},
    end::{Cause, Left},
    expr::Tri,
    file_worker::Worker,
    workflow::{Job, What, Workflow},
};

/// The name of the artifact when the workflow names none.
const ARTIFACT: &str = "github-pages";
/// The most of what azproxy said that a line of the summary holds.
const MOST_SAID: usize = 400;
/// The most sentences of azproxy beside a deploy that went well.
const MOST_NOTES: usize = 10;
/// azproxy ends with this code when no server of the site answers: it is asked once more after a while.
const NO_SERVER: i32 = 75;
const LATER: Duration = Duration::from_secs(30);

/// Where the pages go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub network: String,
    pub site: Option<String>,
    /// The share of the visitors that get the new version; without it azproxy decides as for every deploy.
    pub percent: Option<u8>,
}

impl Target {
    /// `NETWORK` or `NETWORK/HOST`.
    pub fn parse(text: &str, percent: Option<u8>) -> Result<Target, String> {
        let (network, site) = text.split_once('/').map_or((text, None), |(network, site)| (network, Some(site)));
        let plain = |word: &str| !word.is_empty() && !word.starts_with('-') && word.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'));
        if !plain(network) || !site.is_none_or(plain) {
            return Err(format!("--pages-to {text:?}: a network of azproxy, or NETWORK/HOST"));
        }
        Ok(Target { network: network.to_string(), site: site.map(str::to_string), percent })
    }

    pub fn arguments(&self, folder: &Path) -> Vec<String> {
        let mut out = vec!["deploy".to_string(), folder.display().to_string(), "--network".to_string(), self.network.clone()];
        if let Some(site) = &self.site {
            out.extend(["--site".to_string(), site.clone()]);
        }
        if let Some(percent) = self.percent {
            out.extend(["--percent".to_string(), percent.to_string()]);
        }
        out
    }
}

/// `pages.deploy` of azci.json.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub host: String,
    pub how: How,
    pub commit: Option<String>,
}

impl Site {
    fn arguments(&self, folder: &Path) -> Vec<String> {
        let mut out: Vec<String> = ["deploy", &folder.display().to_string(), "--site", &self.host, "--key-stdin", "--json"].map(str::to_string).to_vec();
        if let Some(commit) = &self.commit {
            out.extend(["--commit".to_string(), commit.clone()]);
        }
        match self.how {
            How::Preview => out.push("--preview".to_string()),
            How::Ask => out.push("--ask".to_string()),
            How::Live => {}
        }
        out
    }

    /// The answer of azproxy, one line of JSON, as a line of the summary.
    fn said(&self, good: bool, out: &str, errors: &str) -> Result<String, String> {
        let answer: Value = serde_json::from_str(out.trim()).unwrap_or(Value::Null);
        let of = |name: &str| answer[name].as_str().map(|text| crate::textfmt::one_line(text, MOST_SAID)).filter(|text| !text.is_empty());
        if !good || !answer.is_object() {
            return Err(of("message").or_else(|| of("error")).unwrap_or_else(|| format!("azproxy deploy: {}", reason(errors))));
        }
        let version = answer["version"].as_u64().map(|number| format!("version {number}")).or_else(|| of("version").map(|name| format!("version {name}"))).unwrap_or_else(|| "a version".to_string());
        match (self.how, answer["did"].as_str()) {
            (How::Preview, Some("preview")) => Ok(format!("{version} of {} is a preview{}{}", self.host, of("link").map(|link| format!(": {link}")).unwrap_or_default(), answer["until"].as_u64().map(|until| format!(", until {}", crate::clock::iso_time(until.saturating_mul(1000)))).unwrap_or_default())),
            (How::Ask, Some("waits")) => Ok(format!("{version} of {} waits for your yes", self.host)),
            (How::Live, Some("live")) => Ok(format!("{version} of {} is live", self.host)),
            (_, did) => Err(format!("{} was asked to take a version as {}, and it says {:?}", self.host, self.how.word(), did.map_or(String::new(), |did| crate::textfmt::one_line(did, 40)))),
        }
    }

    /// Packs a folder, signs it with the key and brings it to the servers of the site. `home`: a private folder for what azproxy keeps.
    pub fn deploy(&self, folder: &Path, key: &str, home: &Path) -> Result<String, String> {
        crate::private::make_folder(home).map_err(|e| crate::fsio::io_error(home, &e))?;
        let mut again = true;
        loop {
            // no key is among the words or the variables of a process
            let key = Input::Bytes(Zeroizing::new(format!("{}\n", key.trim()).into_bytes()));
            let ran = start(&self.arguments(folder)).variable(HOME_OF_AZPROXY, home).input(key).run().map_err(|e| e.to_string())?;
            if ran.end == End::Code(NO_SERVER) && std::mem::take(&mut again) {
                std::thread::sleep(LATER);
                continue;
            }
            let errors = ran.err.text();
            return match ran.end {
                End::Code(code) => self.said(code == 0, &ran.out.text(), &errors).map(|said| with_notes(said, &errors)),
                end => Err(format!("azproxy {end}")),
            };
        }
    }
}

/// What a job that deploys pages takes: the name of the artifact, the folder it is made of, and whether the `if:` of the job is known to be true. The
/// one of the step is looked at when the job runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deploy {
    pub artifact: String,
    pub uploaded: Uploaded,
    pub wanted: bool,
}

/// The action that hands the pages to GitHub.
pub static DEPLOYS: &str = "actions/deploy-pages";

/// The deploy of a job, when it has a step `actions/deploy-pages`.
pub fn deploy_of(workflow: &Workflow, job: &Job) -> Option<Deploy> {
    job.steps.iter().find_map(|step| match &step.what {
        What::Uses { action, with, .. } if action == DEPLOYS => {
            let artifact = with.get("artifact_name").filter(|name| !name.is_empty()).cloned().unwrap_or_else(|| ARTIFACT.to_string());
            let uploaded = ci_handover::uploaded(workflow, &artifact);
            Some(Deploy { artifact, uploaded, wanted: job.condition == Tri::True })
        }
        _ => None,
    })
}

/// Whether a job makes the artifact of the pages.
pub fn uploads(job: &Job) -> bool {
    job.steps.iter().any(|step| matches!(&step.what, What::Uses { action, .. } if action == "actions/upload-pages-artifact"))
}

/// The actions of GitHub's pages that a run with `--pages-to` does itself. Without it a job that has them is left to GitHub.
pub fn serves(action: &str) -> bool {
    ["actions/upload-pages-artifact", "actions/configure-pages", DEPLOYS].contains(&action)
}

/// The files that `actions/upload-pages-artifact` takes: the name of the artifact and the folder.
pub fn upload_of(with: &std::collections::BTreeMap<String, String>) -> (String, Vec<String>) {
    let text = |key: &str, default: &str| with.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()).unwrap_or(default).to_string();
    (text("name", ARTIFACT), vec![text("path", "_site")])
}

/// Whether the run has pages to deploy; an error before anything runs when it has none.
pub fn check(entries: &[Entry]) -> Result<(), String> {
    if entries.iter().any(|e| e.pages.is_some()) { Ok(()) } else { Err("--pages-to: no job of this run deploys pages (actions/deploy-pages)".to_string()) }
}

/// The azproxy that gets the key: the one that is set, else the one in the folder of this azci, where both are installed together, else the one on `PATH`.
fn program() -> Program {
    let set = std::env::var("AZCI_AZPROXY").ok().filter(|p| !p.is_empty()).map(|set| Program::named(&set));
    let beside = || std::env::current_exe().ok().map(|azci| azci.with_file_name(format!("azproxy{}", std::env::consts::EXE_SUFFIX))).filter(|file| file.is_file());
    set.or_else(|| beside().map(Program::File)).unwrap_or(Program::on_path("azproxy"))
}

/// The variable that tells azproxy its folder.
const HOME_OF_AZPROXY: &str = "AZPROXY_HOME";
/// A deploy that takes longer than this waits for something that does not come.
const DEPLOY_WITHIN: Duration = Duration::from_secs(2 * 60 * 60);

/// It gets no variable of a job, which can hold a token.
fn start(arguments: &[String]) -> Run {
    Run::new(program(), arguments, Env::ours(&[SYSTEM, NETWORK, &[HOME_OF_AZPROXY]]), Time::AtMost(DEPLOY_WITHIN))
}

/// What azproxy says beside a deploy that went well (`azproxy: ...` on its error output): the rules that it could not take over, the notes of a server.
fn with_notes(said: String, errors: &str) -> String {
    let mut notes = errors.lines().filter_map(|line| line.strip_prefix("azproxy: ")).map(|note| crate::textfmt::one_line(note, MOST_SAID)).filter(|note| !note.is_empty());
    let mut out: Vec<String> = std::iter::once(said).filter(|said| !said.is_empty()).collect();
    out.extend(notes.by_ref().take(MOST_NOTES));
    let more = notes.count();
    if more > 0 {
        out.push(format!("and {more} more notes"));
    }
    out.join("; ")
}

/// Why a deploy failed. azproxy prints its notes first and the reason last: here the reason comes first, so that no note takes its place.
fn reason(errors: &str) -> String {
    const MARK: &str = "azproxy: ";
    let starts_line = |at: &usize| *at == 0 || errors.as_bytes()[*at - 1] == b'\n';
    match errors.rmatch_indices(MARK).map(|(at, _)| at).find(starts_line) {
        Some(at) => with_notes(crate::textfmt::one_line(&errors[at + MARK.len()..], MOST_SAID), &errors[..at]),
        None => crate::textfmt::one_line(errors, MOST_SAID),
    }
}

/// Starts azproxy with these arguments. The error is what it said.
pub fn azproxy(arguments: &[String]) -> Result<String, String> {
    let ran = start(arguments).run().map_err(|e| e.to_string())?;
    let errors = ran.err.text();
    match ran.end {
        End::Code(0) => Ok(with_notes(crate::textfmt::one_line(&ran.out.text(), MOST_SAID), &errors)),
        End::Code(_) => Err(format!("azproxy deploy: {}", reason(&errors))),
        end => Err(format!("azproxy deploy {end}")),
    }
}

/// Deploys the pages of every job of the run whose deploy step was left out for it, and judges the job again without that step. `files`: the
/// `azproxy.json` of the pages; `put` brings a folder to the servers.
pub fn publish(worker: &Result<Worker, String>, dir: &Path, entries: &[Entry], files: &Files, done: &mut [Done], put: &dyn Fn(&Path) -> Result<String, String>) {
    let deploys = |left: &Left| left.cause == Cause::DeploysPages;
    for at in 0..entries.len() {
        let Some(deploy) = &entries[at].pages else { continue };
        // the `if` of the step was false, or the job has its own end already
        if !done[at].has_pages_ahead() {
            continue;
        }
        let end = |id: &str| entries.iter().position(|e| e.id == id).map(|k| &done[k].end);
        let bad = entries[at].needs.iter().find(|need| !matches!(end(need), Some(Final::Passed | Final::Unchanged(_))));
        let result = if let Some(need) = bad {
            Err(format!("the pages were not deployed: it needs {need}, which {}", end(need).map_or("is not in this run", Final::past)))
        } else if !deploy.wanted {
            Err("the pages were not deployed: whether its `if:` is true is not known here".to_string())
        } else if !crate::ci_ask::is_folder_name(&deploy.artifact) {
            Err(format!("the pages were not deployed: {:?} is no name of an artifact", deploy.artifact))
        } else {
            let folders: Vec<_> = entries.iter().zip(done.iter()).filter(|(_, d)| d.art.is_some()).map(|(e, _)| art_of(dir, &e.id).join(&deploy.artifact)).filter(|folder| std::fs::symlink_metadata(folder).is_ok_and(|meta| meta.is_dir())).collect();
            match folders.as_slice() {
                [folder] => {
                    let went = match files.get(&entries[at].id) {
                        Some(Ok(file)) => worker.clone().and_then(|worker| ci_handover::lay(worker, dir, &entries[at].id, folder, file)).and_then(|laid| put(laid.folder())).map(|said| match file.note() {
                            Some(note) => format!("{said}; {note}"),
                            None => said,
                        }),
                        Some(Err(why)) => Err(why.text()),
                        None => Err("nobody looked for the azproxy.json of these pages".to_string()),
                    };
                    went.map_err(|why| format!("the pages were not deployed: {why}"))
                }
                [] => Err(format!("the pages were not deployed: no job of the run made the artifact {}", deploy.artifact)),
                _ => Err(format!("the pages were not deployed: {} jobs made an artifact {}", folders.len(), deploy.artifact)),
            }
        };
        match result {
            Ok(said) => {
                let note = [std::mem::take(&mut done[at].note), crate::terminal::plain(&said)];
                done[at].note = note.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("; ");
                done[at].judge_again(|left| left.retain(|one| !deploys(one)));
            }
            Err(why) => done[at].end = Final::Failed(why),
        }
    }
}

#[cfg(test)]
#[path = "ci_pages_test.rs"]
mod tests;
