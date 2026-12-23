//! The machine that sent a job to a box follows it from here. `azci __remote CODE` is one process for one job folder of this
//! machine (see `src/remote.rs`): it sends the files and the signed job with `detach`, takes the code the box gives the job,
//! and from then on asks the box for the log from the byte it has, until the job has ended and the files it wrote are in the
//! work folder. The connection may break and the box may restart: the follower asks again, the same way, for ten minutes, and
//! then ends without an answer (the job reads as lost until the next command that names its code starts a follower again).
//! A cancel (the `cancel` file of the job folder) is sent to the box as a signed message, and the box's answer ends the job.
//!
//! The log of the job folder is the log of the box and no other text, so the length of the file is the place to go on from.
//! What the follower has to say about its connection goes in the record (`note`) and in `remote.err`.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use iroh::endpoint::Connection;

use crate::{
    ci_remote::{self, Parts},
    ci_run::Fault,
    clock::{now_ms, now_s},
    job::{Job, State, Status, Store},
    refusal::{self, Refusal},
    remote::{self, Record},
};

use super::{
    blobs::{self, BlobStore},
    ci_net,
    client::{self, Files, Follow, Outcome, Secrets, SubmitError, Target},
    endpoint::{self, Bound, Lan},
    keys::{self, Identity},
    limits::*,
    rights, seal,
    util::Home,
};

/// What the follower takes from the machine: the folder of the mesh files, the key, and how it looks for the box.
pub struct Setup {
    pub home: Home,
    pub identity: Identity,
    pub relay: Option<String>,
    pub lan: Lan,
    /// How long the box may stay silent before the follower ends with no answer.
    pub give_up: Duration,
    /// How long a second follower waits for the lock of the job until it takes the holder as a follower that runs.
    pub alone_wait: Duration,
    /// The packed secrets of the job, when this follower is the one that sends it.
    pub secrets: azlin_secrets::Zeroizing<Vec<u8>>,
}

/// `azci __remote CODE`. The secrets of the job come over the standard input.
pub fn follow(store: &Store, job: &Job) -> Result<(), String> {
    let mut secrets = azlin_secrets::Zeroizing::new(Vec::new());
    std::io::Read::read_to_end(&mut std::io::Read::take(std::io::stdin(), crate::secrets::LARGEST_PACK as u64), &mut secrets).map_err(|e| format!("reading the job's secrets: {e}"))?;
    let home = Home::open_quietly()?;
    let identity = keys::load_or_create(&home)?;
    let relay = crate::mesh::settings::load(store).relay;
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
    runtime.block_on(follow_in(&Setup { home, identity, relay, lan: Lan::Look, give_up: if ci_remote::is_one(job) { CI_GIVE_UP } else { FOLLOW_GIVE_UP }, alone_wait: crate::fsio::LOCK_GRACE, secrets }, store, job))
}

/// The follower of one job folder. Only one runs for a folder: a second one ends at once. The lock on `follow.lock` goes with the
/// process, however it ends.
pub async fn follow_in(setup: &Setup, store: &Store, job: &Job) -> Result<(), String> {
    let Some(_alone) = crate::fsio::lock_file_for(&job.dir.join("follow.lock"), setup.alone_wait)? else { return Ok(()) };
    let mut record = remote::read(job).ok_or_else(|| format!("job {} runs on no member of the mesh", job.code))?;
    let beating = tokio::spawn(beat(job.clone()));
    let result = run(setup, store, job, &mut record).await;
    beating.abort();
    result
}

/// How the box says the job is: the box is asked, and has 20 seconds to answer.
pub fn state_on_box(store: &Store, job: &Job) -> Result<String, String> {
    let record = remote::read(job).ok_or_else(|| format!("job {} runs on no member of the mesh", job.code))?;
    let code = record.job.ok_or("the box has not started the job")?;
    let home = Home::open()?;
    let identity = keys::load_or_create(&home)?;
    let target = client::target_named(&home, &identity.id_hex(), Some(&record.node))?;
    let relay = crate::mesh::settings::load(store).relay;
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
    let state = runtime.block_on(async {
        let bound = endpoint::bind(&identity, relay.as_deref(), Lan::Look).await?;
        let asking = async {
            let conn = endpoint::connect(&bound.endpoint, target.endpoint_id()?, &target.hints).await?;
            let state = client::job_state(&conn, &identity, &target.id, &code, now_s()).await.map_err(|e| e.why().to_string());
            conn.close(0u32.into(), b"done");
            state
        };
        let answer = tokio::time::timeout(Duration::from_secs(20), asking).await.unwrap_or_else(|_| Err("no answer within 20 seconds".to_string()));
        bound.endpoint.close().await;
        answer
    })?;
    if state.status == "running" {
        return Ok("running".to_string());
    }
    let exit = state.exit.map_or(String::new(), |exit| format!(" (exit {exit})"));
    Ok(format!("{}{exit}, {} s there", state.status, state.seconds))
}

/// Tells the job folder that its follower is there, once a second.
async fn beat(job: Job) {
    loop {
        job.beat();
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Returns once the job has been asked for a cancel.
async fn cancel_asked(job: &Job) {
    while !job.cancel_requested() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Writes how the job ended, with a last line for the log when there is something to say.
fn end(job: &Job, status: Status, exit: Option<i32>, line: Option<&str>) {
    if let Some(line) = line {
        end_note(job, line);
    }
    let mut state = job.state();
    state.status = status;
    state.exit = exit;
    state.ended_ms = now_ms();
    let _ = job.write_state(&state);
}

/// The end of a job that says nothing about the job: a workflow run reads the fault and sends the job elsewhere.
fn end_fault(job: &Job, fault: &Fault, status: Status, exit: Option<i32>) {
    let (Fault::TurnedAway(line) | Fault::Lost(line)) = fault;
    ci_remote::note_fault(job, fault);
    end(job, status, exit, Some(line));
}

fn note(job: &Job, record: &mut Record, text: &str) {
    if record.note != text {
        record.note = text.to_string();
        let _ = remote::write(job, record);
    }
}

async fn run(setup: &Setup, store: &Store, job: &Job, record: &mut Record) -> Result<(), String> {
    let me = setup.identity.id_hex();
    let target = match client::target_named(&setup.home, &me, Some(&record.node)) {
        Ok(target) => target,
        Err(why) => {
            let line = format!("{why}\nNext: azci list shows the machines this one can send a job to");
            end_fault(job, &Fault::TurnedAway(line), Status::Failed, Some(127));
            return Ok(());
        }
    };
    let bound = match endpoint::bind(&setup.identity, setup.relay.as_deref(), setup.lan).await {
        Ok(bound) => bound,
        Err(why) => {
            end_fault(job, &Fault::TurnedAway(format!("no connection can be made from this machine: {why}")), Status::Failed, Some(127));
            return Ok(());
        }
    };
    let blob_store = BlobStore::open(setup.home.blobs_dir())?;
    let gone = if record.job.is_none() { send(setup, store, job, record, &bound, &target, &blob_store).await } else { false };
    if !gone {
        attach_until_ended(setup, job, record, &bound, &target, &blob_store).await;
    }
    bound.endpoint.close().await;
    Ok(())
}

/// Sends the files and the job to the box and writes its code into the record. Returns true when the job ended here (it could
/// not be sent, or it was cancelled first): the state says how.
async fn send(setup: &Setup, store: &Store, job: &Job, record: &mut Record, bound: &Bound, target: &Target, blob_store: &BlobStore) -> bool {
    let mut spec = job.spec();
    // a workflow job is a question, not a command: a machine that does not know it fails it
    if !crate::ci_ask::is_ask(&spec.command) {
        spec.command = crate::tool_use::handed_command(&spec.command);
    }
    let built = match Parts::of(job) {
        Some(parts) => ci_net::files_of(&parts),
        None => blobs::build_manifest(&job.work(), &remote::sent(job)),
    };
    let (manifest, paths) = match built {
        Ok(pair) => pair,
        Err(why) => {
            end(job, Status::Failed, Some(127), Some(&format!("the files of the job: {why}")));
            return true;
        }
    };
    let tools: Vec<(String, PathBuf)> = spec.tools.iter().map(|used| (used.digest.clone(), crate::tool_use::blob(store, used))).collect();
    let sending = async {
        let never = |why: String| (false, why);
        let conn = endpoint::connect(&bound.endpoint, target.endpoint_id().map_err(never)?, &target.hints).await.map_err(|why| {
            (false, format!("{} cannot be reached: {why}. The job did not run\nNext: start the listener on {} (azci mesh serve), and check that both machines are on one network or share a relay", target.name, target.name))
        })?;
        let secrets = if setup.secrets.is_empty() {
            None
        } else {
            may_have(setup, bound, &conn, target).await.map_err(|why| (false, format!("{}: {why}", target.name)))?;
            let verify = client::my_list(&setup.home).and_then(|signed| signed.list.find(&target.id).ok_or_else(|| format!("{} is no member any more", target.name))?.verify_keys()).map_err(never)?;
            let key = seal::ask_key(&conn, &setup.identity.id_hex(), &target.id, &verify).await.map_err(|why| (false, format!("{}: {why}", target.name)))?;
            Some(Secrets { key, pack: &setup.secrets })
        };
        let started = client::start_sealed(&conn, &setup.identity, &target.id, blob_store, Files { manifest, paths, tools }, &spec, now_s(), secrets).await;
        conn.close(0u32.into(), b"started");
        started.map_err(|SubmitError { why, ran }| (ran, if ran && !ci_remote::is_one(job) { format!("{why}. The job may have begun on {} and is NOT run again here", target.name) } else { why }))
    };
    let code = tokio::select! {
        sent = sending => sent,
        () = cancel_asked(job) => {
            end(job, Status::Cancelled, None, None);
            return true;
        }
    };
    match code {
        Ok(code) => {
            record.job = Some(code);
            let _ = remote::write(job, record);
            let mut state = State::new(Status::Running);
            state.started_ms = now_ms();
            let _ = job.write_state(&state);
            false
        }
        Err((ran, why)) => {
            // a job that may have begun is lost, not turned away: that counts as a try
            let fault = if ran { Fault::Lost(why) } else { Fault::TurnedAway(why) };
            end_fault(job, &fault, Status::Failed, Some(127));
            true
        }
    }
}

/// Whether the box may have every secret of `pack`, by the newest settings that this machine, the box and the machine with the owner key
/// have. A box that follows newer ones than it hands over gets none.
async fn may_have(setup: &Setup, bound: &Bound, conn: &Connection, target: &Target) -> Result<(), String> {
    let home = &setup.home;
    client::ask_keeper(&bound.endpoint, home, &setup.identity.id_hex(), &target.id).await;
    let pong = client::ping(conn).await?;
    // drop: only a line to print; a box with newer settings than the ones that came is refused below
    let _ = client::sync_list(conn, home, &pong).await;
    let applied = rights::applied(home, &target.id)?.ok_or(Refusal::Unreadable(refusal::Fault::NoNetwork))?;
    if let Some(version) = pong["rights"]["epoch"].as_u64().filter(|version| *version > applied.version) {
        return Err(Refusal::Withheld { version }.into());
    }
    let values = crate::secrets::unpack(&setup.secrets)?;
    Ok(applied.may_see_all(values.keys().map(String::as_str))?)
}

/// Asks the box for the log of the job, and for its end, until it has them, or until the box has not answered for
/// `give_up` (then the follower ends with no answer).
async fn attach_until_ended(setup: &Setup, job: &Job, record: &mut Record, bound: &Bound, target: &Target, blob_store: &BlobStore) {
    let Some(code) = record.job.clone() else { return };
    let (mut wait, mut last_answer) = (FOLLOW_RETRY[0], Instant::now());
    loop {
        match attach_once(setup, job, bound, target, blob_store, &code, &mut last_answer).await {
            Ok(outcome) => {
                note(job, record, "");
                finish(job, record, &outcome);
                return;
            }
            Err(Follow::Refused(why)) => {
                end_fault(job, &Fault::Lost(format!("{}: {why}", target.name)), Status::Failed, None);
                return;
            }
            Err(Follow::Broken(why)) => {
                if last_answer.elapsed() > setup.give_up {
                    let line = format!("{} did not answer for {} s ({why}); `azci status {}` asks it again", target.name, setup.give_up.as_secs(), job.code);
                    note(job, record, &line);
                    if ci_remote::is_one(job) {
                        // the run gives the job up now: a written end keeps every later command from following it again
                        end_fault(job, &Fault::Lost(format!("no answer for {} s ({why})", setup.give_up.as_secs())), Status::Lost, None);
                    }
                    return;
                }
                note(job, record, &format!("{} does not answer ({why}); asking again", target.name));
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(FOLLOW_RETRY[1]);
            }
        }
    }
}

/// One connection: the log from the byte this folder has, until the box says the job has ended. A cancel that is asked for goes
/// to the box over the same connection.
async fn attach_once(setup: &Setup, job: &Job, bound: &Bound, target: &Target, blob_store: &BlobStore, code: &str, last_answer: &mut Instant) -> Result<Outcome, Follow> {
    let id = target.endpoint_id().map_err(Follow::Refused)?;
    let conn = endpoint::connect(&bound.endpoint, id, &target.hints).await.map_err(Follow::Broken)?;
    *last_answer = Instant::now();
    let mut log = fs::OpenOptions::new().create(true).append(true).open(job.log_path()).map_err(|e| Follow::Refused(format!("the log of the job: {e}")))?;
    let offset = log.metadata().map_or(0, |m| m.len());
    let work = job.work();
    let attaching = client::attach(&conn, &setup.identity, &target.id, blob_store, code, offset, Some(&work), &mut log, now_s());
    tokio::pin!(attaching);
    let mut cancelled: Option<Instant> = None;
    let queued = job.queued_ms().unwrap_or_else(now_ms);
    let mut disk = crate::disk_guard::Watch::over(&job.dir);
    let outcome = loop {
        tokio::select! {
            outcome = &mut attaching => break outcome,
            () = tokio::time::sleep(Duration::from_millis(200)) => {
                if cancelled.is_none() && job.cancel_requested() {
                    cancelled = Some(Instant::now());
                    let _ = tokio::time::timeout(CANCEL_WAIT, client::cancel_job(&conn, &setup.identity, &target.id, code, now_s())).await;
                }
                // what the other machine does or says is not waited for without an end
                if cancelled.is_some_and(|at| at.elapsed() > CANCEL_WAIT) {
                    break Err(Follow::Refused("the machine did not end the job after the cancel".to_string()));
                }
                if now_ms().saturating_sub(queued) > MAX_FOLLOW_S * 1000 {
                    break Err(Follow::Refused(format!("no end after {} hours", MAX_FOLLOW_S / 3600)));
                }
                if let Some(why) = disk.full() {
                    break Err(Follow::Refused(why));
                }
            }
        }
    };
    conn.close(0u32.into(), b"done");
    // the box was there until now, however long the connection held: the time to give up is counted from here
    *last_answer = Instant::now();
    outcome
}

/// The job has ended on the box: the state says how, after the files it wrote are here.
fn finish(job: &Job, record: &Record, outcome: &Outcome) {
    if let Some(dir) = &record.out {
        copy_out(job, Path::new(dir), &outcome.written);
    }
    let status = Status::parse(&outcome.status).filter(|status| status.is_final()).unwrap_or(Status::Failed);
    let exit = outcome.exit.and_then(|exit| i32::try_from(exit).ok());
    // the answer to a workflow job is judged before the job reads as passed for anybody
    if ci_remote::is_one(job) && matches!(status, Status::Passed | Status::Failed) {
        if let Err(why) = crate::ci_ask::judge(&crate::ci_ask::digest_of(&job.spec().command), status.name(), exit, &job.work()) {
            end_fault(job, &Fault::Lost(why), Status::Lost, None);
            return;
        }
    }
    end(job, status, exit, None);
}

/// The files the job wrote, copied to the folder `--out` named. A link is left in the work folder and named in the log:
/// the file it points at is a file of this machine, and the copy would carry its bytes into the folder.
fn copy_out(job: &Job, dir: &Path, written: &[String]) {
    let work = job.work();
    for name in written {
        let (from, to) = (work.join(name), dir.join(name));
        match fs::symlink_metadata(&from) {
            Ok(found) if found.file_type().is_symlink() => {
                end_note(job, &format!("{name}: a link stays in the work folder, its target is a file of this machine"));
                continue;
            }
            Ok(found) if !found.is_file() => continue,
            Err(e) => {
                end_note(job, &format!("{name}: {e}"));
                continue;
            }
            Ok(_) => {}
        }
        let copied = to.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::copy(&from, &to).map(|_| ()));
        if let Err(e) = copied {
            end_note(job, &format!("{}: {e}", to.display()));
        }
    }
}

/// A last line for the log of the job.
fn end_note(job: &Job, line: &str) {
    if let Ok(mut log) = fs::OpenOptions::new().create(true).append(true).open(job.log_path()) {
        let _ = std::io::Write::write_all(&mut log, format!("AzCI: {line}\n").as_bytes());
    }
}

#[cfg(test)]
#[path = "remote_test.rs"]
mod tests;
