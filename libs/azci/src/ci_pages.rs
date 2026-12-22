//! The pages of a workflow (`azci run ci:push --pages-to NETWORK[/HOST]`): the folder that `actions/upload-pages-artifact` takes is an
//! artifact of the run like any other, and where `actions/deploy-pages` would hand it to GitHub, azci hands it to `azproxy deploy`, which
//! packs it for the servers of the network and puts it on each of them with the keys that azproxy holds. Without `--pages-to` a job that
//! deploys pages is left out, as every job that publishes.
//!
//! The deploy comes after the last job of the run, once, and only when every job that it waits for passed and its `if:` is known to be
//! true. A deploy that was asked for and did not happen makes the run red.

use std::{path::Path, process::Command};

use crate::{
    ci_run::{art_of, Done, Entry, Fate, Final},
    expr::Tri,
    workflow::{Job, What},
};

/// The name of the artifact when the workflow names none.
const ARTIFACT: &str = "github-pages";
/// The most of what azproxy said that a line of the summary holds.
const MOST_SAID: usize = 400;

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

    fn arguments(&self, folder: &Path) -> Vec<String> {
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

/// What a job that deploys pages takes: the name of the artifact, and whether its `if:` is known to be true.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deploy {
    pub artifact: String,
    pub wanted: bool,
}

/// The deploy of a job, when it has a step `actions/deploy-pages`.
pub fn deploy_of(job: &Job) -> Option<Deploy> {
    job.steps.iter().find_map(|step| match &step.what {
        What::Uses { action, with, .. } if action == "actions/deploy-pages" => Some(Deploy {
            artifact: with.get("artifact_name").filter(|name| !name.is_empty()).cloned().unwrap_or_else(|| ARTIFACT.to_string()),
            wanted: job.condition == Tri::True && step.condition == Tri::True,
        }),
        _ => None,
    })
}

/// The actions of GitHub's pages that a run with `--pages-to` does itself. Without it a job that has them is left to GitHub.
pub fn serves(action: &str) -> bool {
    ["actions/upload-pages-artifact", "actions/configure-pages", "actions/deploy-pages"].contains(&action)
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

/// Starts azproxy with these arguments. The error is what it said.
pub fn azproxy(arguments: &[String]) -> Result<String, String> {
    let program = std::env::var("AZCI_AZPROXY").ok().filter(|p| !p.is_empty()).unwrap_or_else(|| "azproxy".to_string());
    let out = Command::new(&program).args(arguments).stdin(std::process::Stdio::null()).output().map_err(|e| format!("{program}: {e}"))?;
    let said = |bytes: &[u8]| crate::textfmt::one_line(&String::from_utf8_lossy(bytes), MOST_SAID);
    if out.status.success() { Ok(said(&out.stdout)) } else { Err(format!("{program} deploy: {}", said(&out.stderr))) }
}

/// Deploys the pages of every job of the run that asks for it, and puts how it went in place of the end of that job.
pub fn publish(dir: &Path, entries: &[Entry], done: &mut [Done], target: &Target, run: &dyn Fn(&[String]) -> Result<String, String>) {
    for at in 0..entries.len() {
        let Some(deploy) = &entries[at].pages else { continue };
        // a job that is left out for another reason, or that waits for one that did not pass, has its own end already
        if !matches!(&entries[at].fate, Fate::Skip(why) if why.contains("publishes")) {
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
                [folder] => run(&target.arguments(folder)).map_err(|why| format!("the pages were not deployed: {why}")),
                [] => Err(format!("the pages were not deployed: no job of the run made the artifact {}", deploy.artifact)),
                _ => Err(format!("the pages were not deployed: {} jobs made an artifact {}", folders.len(), deploy.artifact)),
            }
        };
        done[at] = match result {
            Ok(said) => Done { note: crate::terminal::plain(&said), node: target.network.clone(), ..Done::without_running(Final::Passed) },
            Err(why) => Done::without_running(Final::Failed(why)),
        };
    }
}

#[cfg(test)]
#[path = "ci_pages_test.rs"]
mod tests;
