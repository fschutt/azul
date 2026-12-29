//! The runs of this machine as GitHub's API tells them: runs, jobs, artifacts, logs, and the start of a run (`github_api.rs`).
//!
//! The number of a run is the number of its code. Only the runs of the repository of the job are told.

use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::{
    ci_run,
    door::{Asked, Provided, Reply},
    door_http::Answer,
    github_api::{broken, but, encoded, good, missing, number_of, only_here, paged, question, unknown, wrote, Local, Said},
    job::Code,
    runs_view::{self, JobRow, RunRow},
    standing::KeptFor,
};

/// How many runs are looked at.
const MOST_RUNS: usize = runs_view::MOST_RUNS;
const MOST_INPUTS: usize = crate::event::MOST_INPUTS;

/// What the report says when a run was asked for that this machine does not have.
static NONE_HERE: &str = "no such run on this machine; GitHub was not asked";
/// The same about artifacts that somebody else's branch or pull request made.
static OF_OTHERS: &str = "artifacts of runs of other branches and pull requests are left out: name the run (gh run download NUMBER)";

struct Run {
    code: Code,
    dir: PathBuf,
    about: Value,
    row: RunRow,
}

/// One artifact of a run.
struct Artifact {
    id: u64,
    name: String,
    job: String,
    folder: PathBuf,
}

/// The size of the files below a folder.
fn size_of(folder: &Path) -> u64 {
    std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.file_type().map_or(0, |kind| if kind.is_dir() { size_of(&entry.path()) } else { entry.metadata().map_or(0, |meta| meta.len()) })).sum()
}

impl Local {
    fn is_mine(&self, about: &Value) -> bool {
        about["origin"].as_str().is_some_and(|origin| self.origin.as_deref() == Some(origin))
    }

    fn run(&self, number: &str) -> Result<Run, Answer> {
        let code = number.parse::<u64>().ok().and_then(Code::from_value).ok_or_else(missing)?;
        let dir = self.store.root.join("ci").join(code.to_string());
        let about = runs_view::about(&dir);
        if !self.is_mine(&about) {
            return Err(missing());
        }
        Ok(Run { code, row: runs_view::run(&self.store, code).ok_or_else(missing)?, dir, about })
    }

    /// The runs of the repository, the newest first.
    fn runs(&self) -> Vec<Run> {
        let folders = std::fs::read_dir(self.store.root.join("ci")).into_iter().flatten().flatten();
        let mut found: Vec<Run> = folders
            .filter_map(|entry| {
                let code = Code::parse(entry.file_name().to_str()?)?;
                let about = runs_view::about(&entry.path());
                self.is_mine(&about).then(|| Some(Run { code, dir: entry.path(), about, row: runs_view::run(&self.store, code)? }))?
            })
            .collect();
        found.sort_by(|a, b| b.row.started_ms.cmp(&a.row.started_ms).then_with(|| a.row.code.cmp(&b.row.code)));
        found.truncate(MOST_RUNS);
        found
    }

    /// Whether the artifacts of a run are listed without its number: those of the main branch, and those of the ref of this job.
    fn keeps_for_me(&self, run: &Run) -> bool {
        match serde_json::from_value::<KeptFor>(run.about["kept_for"].clone()) {
            Ok(of) => of.is_main() || of == self.kept_for,
            Err(_) => false,
        }
    }

    fn run_json(&self, run: &Run) -> Value {
        let id = run.code.value();
        let (status, conclusion) = run.row.standing.answer();
        let at = crate::clock::iso_time(run.row.started_ms);
        let ended = crate::clock::iso_time(run.row.started_ms + run.row.seconds * 1000);
        let path = files_of(run).first().cloned().unwrap_or_default();
        let name = run.about["name"].as_str().map_or_else(|| run.row.title.clone(), str::to_string);
        json!({
            "id": id, "name": name, "display_title": name, "path": path, "workflow_id": number_of(&["workflow", &path]),
            "head_branch": run.about["branch"], "head_sha": run.about["sha"], "event": run.about["event_name"], "status": status, "conclusion": conclusion,
            "run_number": run.about["number"].as_u64().unwrap_or(1), "run_attempt": 1, "created_at": at, "run_started_at": at, "updated_at": ended,
            "url": self.url(&format!("/actions/runs/{id}")), "html_url": self.page(&format!("/actions/runs/{id}")), "jobs_url": self.url(&format!("/actions/runs/{id}/jobs")),
            "logs_url": self.url(&format!("/actions/runs/{id}/logs")), "artifacts_url": self.url(&format!("/actions/runs/{id}/artifacts")), "pull_requests": [], "repository": self.repository_json(),
        })
    }

    fn job_json(&self, run: &Run, job: &JobRow) -> Value {
        let (status, conclusion) = job.standing.answer();
        let id = job_number(run, job);
        let steps: Vec<Value> = job.code.iter().flat_map(|code| runs_view::steps(&self.store, code)).map(|step| {
            let (status, conclusion) = step.standing.answer();
            json!({"number": step.number, "name": step.label, "status": status, "conclusion": conclusion})
        }).collect();
        let at = crate::clock::iso_time(run.row.started_ms);
        json!({
            "id": id, "run_id": run.code.value(), "run_attempt": 1, "name": job.name, "status": status, "conclusion": conclusion, "head_sha": run.about["sha"], "head_branch": run.about["branch"], "steps": steps,
            "started_at": at, "completed_at": conclusion.map(|_| crate::clock::iso_time(run.row.started_ms + job.seconds * 1000)), "labels": ["ubuntu-latest"], "runner_name": if job.node.is_empty() { "azci" } else { &job.node },
            "url": self.url(&format!("/actions/jobs/{id}")), "html_url": self.page(&format!("/actions/runs/{}/job/{id}", run.code.value())),
        })
    }

    fn artifacts(&self, run: &Run) -> Vec<Artifact> {
        let gone = self.kept(crate::github_kept::GONE).unwrap_or_default();
        let mut found: Vec<Artifact> = run
            .row
            .jobs
            .iter()
            .flat_map(|job| std::fs::read_dir(ci_run::art_of(&run.dir, &job.name)).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| (job.name.clone(), entry)))
            .map(|(job, entry)| {
                let name = entry.file_name().to_string_lossy().into_owned();
                Artifact { id: number_of(&["artifact", &run.code.to_string(), &job, &name]), name, job, folder: entry.path() }
            })
            .filter(|one| gone[one.id.to_string()].is_null())
            .collect();
        found.sort_by(|a, b| (&a.name, &a.job).cmp(&(&b.name, &b.job)));
        found
    }

    fn artifact_json(&self, run: &Run, one: &Artifact) -> Value {
        json!({
            "id": one.id, "name": one.name, "size_in_bytes": size_of(&one.folder), "expired": false, "created_at": crate::clock::iso_time(run.row.started_ms),
            "url": self.url(&format!("/actions/artifacts/{}", one.id)), "archive_download_url": self.url(&format!("/actions/artifacts/{}/zip", one.id)),
            "workflow_run": {"id": run.code.value(), "head_branch": run.about["branch"], "head_sha": run.about["sha"]},
        })
    }

    fn artifact(&self, id: &str) -> Result<(Run, Artifact), Answer> {
        self.runs().into_iter().find_map(|run| self.artifacts(&run).into_iter().find(|one| one.id.to_string() == id).map(|one| (run, one))).ok_or_else(missing)
    }

    pub fn has_artifact(&self, id: &str) -> bool {
        self.artifact(id).is_ok()
    }

    /// The jobs of the runs of a commit, as its checks.
    pub fn jobs_at(&self, sha: &str) -> Vec<Value> {
        let check = |run: &Run, job: &JobRow| {
            let mut one = self.job_json(run, job);
            one["details_url"] = one["html_url"].clone();
            for (key, value) in [("workflow", run.about["name"].clone()), ("event", run.about["event_name"].clone()), ("app", json!({"slug": "github-actions", "name": "GitHub Actions"})), ("output", json!({"title": null, "summary": null, "text": null}))] {
                one[key] = value;
            }
            one
        };
        self.runs().iter().filter(|run| run.about["sha"] == sha).flat_map(|run| run.row.jobs.iter().map(|job| check(run, job)).collect::<Vec<_>>()).collect()
    }

    fn job(&self, id: &str) -> Result<(Run, JobRow), Answer> {
        self.runs().into_iter().find_map(|run| run.row.jobs.iter().find(|job| job_number(&run, job).to_string() == id).cloned().map(|job| (run, job))).ok_or_else(missing)
    }

    /// The workflow files of the checkout: the path, the name.
    fn workflows(&self) -> Vec<(String, String)> {
        let mut files: Vec<String> = std::fs::read_dir(self.root.join(".github/workflows")).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| name.ends_with(".yml") || name.ends_with(".yaml")).collect();
        files.sort();
        files.into_iter().map(|file| (format!(".github/workflows/{file}"), crate::job_run::workflow_name(&self.root.join(".github/workflows").join(&file).display().to_string()))).collect()
    }

    /// A workflow by its number, its path or the name of its file.
    fn workflow(&self, asked: &str) -> Result<(String, String), Answer> {
        self.workflows().into_iter().find(|(path, _)| path == asked || path.rsplit('/').next() == Some(asked) || number_of(&["workflow", path]).to_string() == asked).ok_or_else(missing)
    }

    fn workflow_json(&self, (path, name): &(String, String)) -> Value {
        let id = number_of(&["workflow", path]);
        json!({"id": id, "name": name, "path": path, "state": "active", "url": self.url(&format!("/actions/workflows/{id}")), "html_url": self.page(&format!("/blob/HEAD/{path}"))})
    }

    fn list(&self, asked: &Asked<'_>, only: Option<&str>) -> Said {
        let fits = |name: &str, value: Option<&str>| asked.asks(name).is_none_or(|wanted| value == Some(wanted));
        let runs = self
            .runs()
            .iter()
            .filter(|run| only.is_none_or(|path| files_of(run).iter().any(|file| file == path)))
            .map(|run| self.run_json(run))
            .filter(|run| fits("branch", run["head_branch"].as_str()) && fits("event", run["event"].as_str()) && fits("head_sha", run["head_sha"].as_str()))
            .filter(|run| fits("status", run["status"].as_str()) || fits("status", run["conclusion"].as_str()))
            .collect();
        only_here(paged(asked, runs, Some("workflow_runs")), NONE_HERE)
    }

    fn start(&self, workflow: &str, body: &mut dyn Read) -> Said {
        let (path, _) = self.workflow(workflow)?;
        let value = question(body)?;
        let asked = value["ref"].as_str().unwrap_or("");
        let name = value["ref"].as_str().and_then(|name| self.runs_on(name)).ok_or_else(|| Answer::error(422, &format!("No ref found for: {}", crate::textfmt::cut(value["ref"].as_str().unwrap_or(""), 80))))?;
        if self.commit_of(asked) != self.commit_in_the_clone(asked) {
            return Ok(unknown("a run on a branch or a tag that a job has moved here: a run starts on what the clone has"));
        }
        let text = self.file_at(&name, &path).ok_or_else(missing)?;
        if !crate::workflow::starts_by(&text, "workflow_dispatch") {
            return Err(Answer::error(422, "Workflow does not have 'workflow_dispatch' trigger"));
        }
        let mut inputs = Vec::new();
        for (key, value) in value["inputs"].as_object().into_iter().flatten() {
            let text = match value {
                Value::String(text) => text.clone(),
                Value::Bool(_) | Value::Number(_) => value.to_string(),
                _ => return Err(Answer::error(422, &format!("the input {} is no text", crate::textfmt::cut(key, 60)))),
            };
            inputs.push((key.clone(), text));
        }
        // a run says its inputs in the same order whatever the order of the question was
        inputs.sort();
        if inputs.len() > MOST_INPUTS {
            return Err(Answer::error(422, "there are too many inputs"));
        }
        crate::workflow::check_dispatch(&text, &inputs).map_err(|why| Answer::error(422, &why))?;
        let run = (self.dispatch)(&path, &name, &inputs).map_err(|why| Answer::error(422, &format!("azci: {why}")))?;
        wrote(Answer { status: 204, headers: Vec::new(), body: Vec::new() }, format!("the run {run} of {path} on {name}, started on this machine"))
    }
}

fn files_of(run: &Run) -> Vec<String> {
    run.about["files"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

fn job_number(run: &Run, job: &JobRow) -> u64 {
    number_of(&["job", &run.code.to_string(), &job.name])
}

/// The address of a file that an answer leads to. GitHub gives one that needs no token either; this one works at the door of this job only.
fn leads_to(rest: &str) -> Said {
    Ok(Provided::whole(Answer { status: 302, headers: vec![("Location".to_string(), format!("https://api.github.com/azci/{rest}"))], body: Vec::new() }))
}

/// The calls under `repos/OWNER/NAME/actions`; `None`: the call is another one.
pub fn answer(local: &Local, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Option<Said> {
    let ["actions", rest @ ..] = rest else { return None };
    Some(match (asked.method, rest) {
        ("GET", ["runs"]) => local.list(asked, None),
        ("GET", ["workflows"]) => paged(asked, local.workflows().iter().map(|one| local.workflow_json(one)).collect(), Some("workflows")),
        ("GET", ["workflows", one]) => local.workflow(one).and_then(|one| good(&local.workflow_json(&one))),
        ("GET", ["workflows", one, "runs"]) => local.workflow(one).and_then(|(path, _)| local.list(asked, Some(&path))),
        ("POST", ["workflows", one, "dispatches"]) => local.start(one, body),
        ("GET", ["runs", id] | ["runs", id, "attempts", "1"]) => only_here(local.run(id).and_then(|run| good(&local.run_json(&run))), NONE_HERE),
        ("GET", ["runs", id, "jobs"] | ["runs", id, "attempts", "1", "jobs"]) => local.run(id).and_then(|run| paged(asked, run.row.jobs.iter().map(|job| local.job_json(&run, job)).collect(), Some("jobs"))),
        ("GET", ["runs", id, "artifacts"]) => local.run(id).and_then(|run| {
            let list = local.artifacts(&run).iter().filter(|one| asked.asks("name").is_none_or(|name| one.name == name)).map(|one| local.artifact_json(&run, one)).collect();
            paged(asked, list, Some("artifacts"))
        }).or_else(|answer| only_here(Err(answer), NONE_HERE)),
        ("GET", ["runs", id, "logs"] | ["runs", id, "attempts", "1", "logs"]) => local.run(id).and_then(|run| leads_to(&format!("logs/{}", run.code.value()))),
        ("POST", ["runs", id, "cancel"]) => local.run(id).and_then(|run| {
            // the numbers of the processes of a run that has ended belong to other programs now
            if !ci_run::is_going(&local.store, run.code) {
                return Err(Answer::error(409, "Cannot cancel a workflow run that is completed."));
            }
            ci_run::cancel_run(&local.store, run.code).map_err(|why| Answer::error(409, &format!("azci: {why}")))?;
            wrote(Answer::json(202, &json!({})), format!("the run {} was told to stop", run.code))
        }),
        ("GET", ["artifacts"]) => {
            // whoever asks for a name alone may not know whose file it is: the file of a pull request is given to a job that names its run
            let (runs, others): (Vec<Run>, Vec<Run>) = local.runs().into_iter().partition(|run| local.keeps_for_me(run));
            let has = |run: &Run| local.artifacts(run).iter().any(|one| asked.asks("name").is_none_or(|name| one.name == name));
            let list = runs.iter().flat_map(|run| local.artifacts(run).into_iter().map(move |one| (run, one))).filter(|(_, one)| asked.asks("name").is_none_or(|name| one.name == name)).map(|(run, one)| local.artifact_json(run, &one)).collect();
            let said = paged(asked, list, Some("artifacts"));
            if others.iter().any(has) { but(said, OF_OTHERS) } else { said }
        }
        ("GET", ["artifacts", id]) => local.artifact(id).and_then(|(run, one)| good(&local.artifact_json(&run, &one))),
        ("GET", ["artifacts", id, "zip"]) => local.artifact(id).and_then(|(_, one)| leads_to(&format!("artifacts/{}/{}.zip", one.id, encoded(&one.name)))),
        ("GET", ["jobs", id]) => local.job(id).and_then(|(run, job)| good(&local.job_json(&run, &job))),
        ("GET", ["jobs", id, "logs"]) => local.job(id).and_then(|(run, job)| leads_to(&format!("job-logs/{}", job_number(&run, &job)))),
        (method, [first, ..]) => Ok(unknown(&format!("{method} repos/{{repo}}/actions/{}", crate::textfmt::cut(first, 40)))),
        _ => return None,
    })
}

/// The log of a job as the run keeps it.
fn log_of(run: &Run, job: &JobRow) -> PathBuf {
    run.dir.join("logs").join(format!("{}.log", ci_run::slug(&job.name)))
}

/// A zip of a folder: a file without a name, that is gone when it was read.
fn zipped(local: &Local, folder: &Path, name: &str) -> Said {
    let place = local.store.root.join("ci-door");
    crate::private::make_folder(&place).map_err(|e| broken(crate::fsio::io_error(&place, &e)))?;
    let path = place.join(format!("{}.zip", crate::door_secrets::word("tmp-").map_err(broken)?));
    let failed = |e: std::io::Error| broken(crate::fsio::io_error(&path, &e));
    let made = crate::private::create_new(&path).map_err(failed).and_then(|mut file| crate::zip_write::folder(folder, &mut file).map_err(broken));
    let opened = made.and_then(|bytes| File::open(&path).map(|file| (file, bytes)).map_err(failed));
    let _ = std::fs::remove_file(&path);
    let (file, bytes) = opened?;
    let headers = vec![("Content-Type".to_string(), "application/zip".to_string()), ("Content-Disposition".to_string(), format!("attachment; filename=\"{}.zip\"", encoded(name)))];
    Ok(Provided { reply: Reply::File { headers, file, bytes }, wrote: None, unknown: None })
}

/// What [`leads_to`] leads to.
pub fn file(local: &Local, parts: &[&str]) -> Option<Said> {
    match parts {
        ["artifacts", id, _] => Some(local.artifact(id).and_then(|(_, one)| zipped(local, &one.folder, &one.name))),
        ["logs", id] => Some(local.run(id).and_then(|run| {
            if !run.row.standing.is_final() {
                return Err(missing());
            }
            zipped(local, &run.dir.join("logs"), "logs")
        })),
        ["job-logs", id] => Some(local.job(id).and_then(|(run, job)| {
            let file = File::open(log_of(&run, &job)).map_err(|_| missing())?;
            let bytes = file.metadata().map_err(broken)?.len();
            Ok(Provided { reply: Reply::File { headers: vec![("Content-Type".to_string(), "text/plain; charset=utf-8".to_string())], file, bytes }, wrote: None, unknown: None })
        })),
        _ => None,
    }
}

#[cfg(test)]
#[path = "github_runs_test.rs"]
mod tests;
