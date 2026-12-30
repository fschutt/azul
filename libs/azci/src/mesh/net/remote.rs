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

use crate::{
    ci_remote::{self, Parts},
    ci_run::Fault,
    clock::{now_ms, now_s},
    end::{self, Agreed, Cause, HadBegun, Left, Silent},
    file_worker::{AtFault, Lay, Tell, Worker},
    job::{Job, Printed, State, Status, Store},
    refusal::{self, Refusal},
    remote::{self, Late, Record},
    step_place::{self, Other, Whose},
};

use azlin_mesh::Member as Membership;

use super::{
    blobs::{self, BlobStore},
    ci_net,
    client::{self, Caller, Files, Follow, NoTarget, Outcome, Pong, Results, Secrets, SubmitError, Target},
    endpoint::{self, Lan},
    keys::{self, Identity},
    limits::*,
    link::Link,
    rights, seal,
    talk::{Begun, JobStatus},
    util::Home,
};

/// The most files that did not come and that the list of the job names one by one; the log names all of them.
const MOST_NAMED: usize = 1000;

/// What the follower takes from the machine: the folder of the mesh files, the key, and how it looks for the box.
pub struct Setup {
    pub home: Home,
    pub identity: Identity,
    pub relay: Option<String>,
    pub lan: Lan,
    /// How long the box may stay silent before the follower ends with no answer.
    pub give_up: Duration,
    /// How long the box of a workflow job is asked after that. What it says then is kept as late.
    pub late: Duration,
    /// How long a second follower waits for the lock of the job until it takes the holder as a follower that runs.
    pub alone_wait: Duration,
    /// After how long the follower goes on over a new link. `None`: a minute before the one it has takes no question any more ([`Link::is_due`]).
    pub renew_after: Option<Duration>,
    /// The packed secrets of the job, when this follower is the one that sends it.
    pub secrets: azlin_secrets::Zeroizing<Vec<u8>>,
}

/// `azci __remote CODE`. The secrets of the job come over the standard input.
pub fn follow(store: &Store, job: &Job) -> Result<(), String> {
    match ready_to_follow(store, job) {
        Ok((setup, runtime)) => runtime.block_on(follow_in(&setup, store, job)),
        Err(why) => cannot_follow(job, why, crate::fsio::LOCK_GRACE),
    }
}

/// What the follower needs of this machine before it asks anybody.
fn ready_to_follow(store: &Store, job: &Job) -> Result<(Setup, tokio::runtime::Runtime), String> {
    let mut secrets = azlin_secrets::Zeroizing::new(Vec::new());
    std::io::Read::read_to_end(&mut std::io::Read::take(std::io::stdin(), crate::secrets::LARGEST_PACK as u64), &mut secrets).map_err(|e| format!("reading the job's secrets: {e}"))?;
    let home = Home::open_quietly()?;
    let identity = keys::load_or_create(&home)?;
    let relay = crate::mesh::settings::load(store).relay;
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
    let give_up = if ci_remote::is_one(job) { CI_GIVE_UP } else { FOLLOW_GIVE_UP };
    Ok((Setup { home, identity, relay, lan: Lan::Look, give_up, late: CI_LATE, alone_wait: crate::fsio::LOCK_GRACE, renew_after: None, secrets }, runtime))
}

/// A follower that could not start (this machine cannot read its own key, for example) says it in the job, unless another one follows the job already.
fn cannot_follow(job: &Job, why: String, alone_wait: Duration) -> Result<(), String> {
    let Some(_alone) = crate::fsio::lock_file_for(&job.dir.join("follow.lock"), alone_wait)? else { return Ok(()) };
    // the follower that had the lock may have written the end of the job meanwhile
    if remote::ended(job) {
        return Ok(());
    }
    let mut record = remote::read(job).ok_or_else(|| format!("job {} runs on no member of the mesh", job.code))?;
    cannot_ask(job, &mut record, why);
    Ok(())
}

/// The follower of one job folder. Only one runs for a folder: a second one ends at once. The lock on `follow.lock` goes with the
/// process, however it ends.
pub async fn follow_in(setup: &Setup, store: &Store, job: &Job) -> Result<(), String> {
    let Some(_alone) = crate::fsio::lock_file_for(&job.dir.join("follow.lock"), setup.alone_wait)? else { return Ok(()) };
    // The follower that had the lock may have written the end of the job meanwhile. A cancel that was written without one still has to reach a box that has it.
    let to_stop = || job.state().status == Status::Cancelled && job.cancel_requested() && remote::read(job).is_some_and(|record| record.job.is_some());
    if remote::ended(job) && !to_stop() {
        return Ok(());
    }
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
    let target = client::target_named(&home, &identity.id(), Some(&record.node)).map_err(|why| why.to_string())?;
    let relay = crate::mesh::settings::load(store).relay;
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
    let state = runtime.block_on(async {
        let bound = endpoint::bind(&identity, relay.as_deref(), Lan::Look).await?;
        let caller = Caller::new(&bound.endpoint, &home, &identity)?;
        let asking = async {
            let link = caller.call(&target).await?;
            let state = client::job_state(&link, &identity, &code, now_s()).await.map_err(|e| e.why().to_string());
            link.close();
            state
        };
        let answer = tokio::time::timeout(Duration::from_secs(20), asking).await.unwrap_or_else(|_| Err("no answer within 20 seconds".to_string()));
        bound.endpoint.close().await;
        answer
    })?;
    let exit = state.exit.map_or(String::new(), |exit| format!(" (exit {exit})"));
    Ok(match state.status {
        JobStatus::Running => "running".to_string(),
        JobStatus::Passed | JobStatus::Partly | JobStatus::Failed | JobStatus::Cancelled | JobStatus::Lost | JobStatus::NotStarted | JobStatus::NotKnown => {
            format!("{}{exit}, {} s there", state.status.word(), state.seconds)
        }
    })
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

/// The end of a job that says nothing about the job: a workflow run reads the fault, and only a job that never began goes elsewhere.
fn end_fault(job: &Job, fault: &Fault, status: Status, exit: Option<i32>) {
    ci_remote::note_fault(job, fault);
    end(job, status, exit, Some(&fault.text()));
}

fn note(job: &Job, record: &mut Record, text: &str) {
    if record.note != text {
        record.note = text.to_string();
        let _ = remote::write(job, record);
    }
}

async fn run(setup: &Setup, store: &Store, job: &Job, record: &mut Record) -> Result<(), String> {
    while let Some(why) = run_on(setup, store, job, record).await {
        // taken: the member after it is asked once, and nobody after that
        let Some(next) = record.next.take() else {
            end_fault(job, &Fault::TurnedAway(why), Status::Failed, Some(127));
            return Ok(());
        };
        end_note(job, &format!("{} did not take the job ({why}); {next} is asked", record.node));
        record.node = next;
        remote::write(job, record).map_err(|e| format!("the record of the job: {e}"))?;
    }
    Ok(())
}

/// Runs the job on the member of the record. The reason comes back when that member turned it away and nothing of it ran.
async fn run_on(setup: &Setup, store: &Store, job: &Job, record: &mut Record) -> Option<String> {
    let target = match client::target_named(&setup.home, &setup.identity.id(), Some(&record.node)) {
        Ok(target) => target,
        // a list that cannot be read just now says nothing about the machine
        Err(NoTarget::NotRead(why)) => {
            cannot_ask(job, record, why);
            return None;
        }
        Err(why @ (NoTarget::NoNetwork | NoTarget::NotInList(_) | NoTarget::Alone | NoTarget::Several(_))) => {
            if record.job.is_some() {
                // its code is here, so it had begun: a machine that is not in the list any more says nothing that counts
                end_fault(job, &Fault::Lost(format!("the job ran on {}, and its result does not count: {why}", record.node)), Status::Lost, None);
            } else {
                let line = format!("{why}\nNext: azci list shows the machines this one can send a job to");
                end_fault(job, &Fault::TurnedAway(line), Status::Failed, Some(127));
            }
            return None;
        }
    };
    let bound = match endpoint::bind(&setup.identity, setup.relay.as_deref(), setup.lan).await {
        Ok(bound) => bound,
        Err(why) => {
            cannot_ask(job, record, format!("no connection can be made from this machine: {why}"));
            return None;
        }
    };
    let ready = BlobStore::open(setup.home.blobs_dir()).and_then(|blobs| Caller::new(&bound.endpoint, &setup.home, &setup.identity).map(|caller| (blobs, caller)));
    let (blob_store, caller) = match ready {
        Ok(ready) => ready,
        Err(why) => {
            cannot_ask(job, record, why);
            bound.endpoint.close().await;
            return None;
        }
    };
    let sent = if record.job.is_none() { send(setup, worker, store, job, record, &caller, &target, &blob_store).await } else { Start::Runs };
    let mut turned_away = None;
    match sent {
        Start::Runs => attach_until_ended(setup, &Worker::of(store), job, record, &caller, &target, &blob_store).await,
        Start::Ended => {}
        Start::TurnedAway(why) => turned_away = Some(why),
    }
    bound.endpoint.close().await;
    turned_away
}

/// This machine cannot talk to the box at all. A job that never left goes to another machine. One with a code has begun, and it does not, whatever is wrong
/// here.
fn cannot_ask(job: &Job, record: &mut Record, why: String) {
    if record.job.is_none() {
        end_fault(job, &Fault::TurnedAway(why), Status::Failed, Some(127));
    } else if ci_remote::is_one(job) {
        let silent = Silent { machine: record.node.clone(), last_ms: None, began: HadBegun::Yes, why };
        end_fault(job, &Fault::StoppedAnswering(silent), Status::Lost, None);
    } else {
        let text = format!("{why}; `azci status {}` asks {} again", job.code, record.node);
        note(job, record, &text);
    }
}

/// What came of sending a job.
#[must_use]
enum Start {
    /// The box has it, and its code is in the record.
    Runs,
    /// The job ended here (it could not be sent, it was cancelled first, or nobody knows whether it began): the state says how.
    Ended,
    /// The box did not take it, and nothing of it ran.
    TurnedAway(String),
}

/// Sends the files and the job to the box and writes its code into the record.
async fn send(setup: &Setup, worker: &Result<Worker, String>, store: &Store, job: &Job, record: &mut Record, caller: &Caller, target: &Target, blob_store: &BlobStore) -> Start {
    let mut spec = job.spec();
    let native = match crate::native_sent::question_of(job) {
        Ok(question) => question,
        Err(why) => {
            end(job, Status::Failed, Some(127), Some(&format!("what is asked of {}: {why}", target.name)));
            return Start::Ended;
        }
    };
    // a workflow job and a native one are questions, not commands: a machine that does not know them fails them
    if let Some(question) = &native {
        spec.command.clone_from(question);
    } else if !crate::ci_ask::is_ask(&spec.command) {
        spec.command = crate::tool_use::handed_command(&spec.command);
    }
    let built = match Parts::of(job) {
        Some(parts) => ci_net::files_of(&parts),
        None => worker.clone().and_then(|worker| blobs::build_manifest(worker, &job.work(), &remote::sent(job))),
    };
    let (manifest, paths) = match built {
        Ok(pair) => pair,
        Err(why) => {
            end(job, Status::Failed, Some(127), Some(&format!("the files of the job: {why}")));
            return Start::Ended;
        }
    };
    let tools: Vec<(String, PathBuf)> = spec.tools.iter().map(|used| (used.digest.clone(), crate::tool_use::blob(store, used))).collect();
    // when the box was asked to start the job: from then on it may have begun
    let asked = std::cell::Cell::new(None);
    let not_known = |why: String| Fault::StoppedAnswering(Silent { machine: target.name.clone(), last_ms: asked.get(), began: HadBegun::NotKnown, why });
    let sending = async {
        let never = |why: String| (Begun::No, format!("{}: {why}", target.name));
        // a machine that was taken out of the network meanwhile gets no file: the call below looks at the list again
        let keeper = caller.ask_keeper(&target.member).await;
        let link = caller.call(target).await.map_err(|why| {
            (Begun::No, format!("{} cannot be reached: {why}. The job did not run\nNext: start the listener on {} (azci mesh serve), and check that both machines are on one network or share a relay", target.name, target.name))
        })?;
        if native.is_some() {
            // the machine decides again; an older azci would hand the question to bash
            let pong = caller.ping(&link).await.map_err(never)?;
            crate::rights::Takes::of(&pong.about["rights"]).takes_native(&crate::rights::kinds_of(&job.spec().command)).map_err(|why| never(why.to_string()))?;
        }
        let secrets = if setup.secrets.is_empty() {
            None
        } else {
            let box_keys = may_have(setup, caller, &link, target).await.map_err(never)?.keys;
            let key = seal::ask_key(&link, &setup.identity.id_text(), &box_keys).await.map_err(never)?;
            Some(Secrets { key, pack: &setup.secrets })
        };
        asked.set(Some(now_ms()));
        // should this program end before the answer is here, whoever looks at the job reads that it may have begun: a run in the fault, a person in the note
        ci_remote::note_fault(job, &not_known("the program that sent it ended before the machine answered".to_string()));
        note(job, record, &format!("sent to {}, which has not said yet that it started it: it may have begun there", target.name));
        let started = client::start_sealed(&link, &setup.identity, blob_store, Files { manifest, paths, tools }, &spec, now_s(), secrets).await;
        link.close();
        started.map(|code| (code, keeper)).map_err(|SubmitError { why, begun }| (begun, why))
    };
    let code = tokio::select! {
        sent = sending => sent,
        () = cancel_asked(job) => {
            ci_remote::forget_fault(job);
            let line = format!("cancelled while it was sent to {}, where it may have begun", target.name);
            end(job, Status::Cancelled, None, asked.get().map(|_| line.as_str()));
            return Start::Ended;
        }
        // a box says that it works on it for as long as it does, also when its disk hangs
        () = tokio::time::sleep(START_MOST) => {
            Err((if asked.get().is_some() { Begun::Maybe } else { Begun::No }, format!("the job did not start within {} hours", START_MOST.as_secs() / 3600)))
        }
    };
    match code {
        Ok((code, keeper)) => {
            record.job = Some(code);
            record.log_from = job.log_bytes();
            record.note = keeper.note(&target.name);
            let _ = remote::write(job, record);
            ci_remote::forget_fault(job);
            let mut state = State::new(Status::Running);
            state.started_ms = now_ms();
            let _ = job.write_state(&state);
            Start::Runs
        }
        Err((Begun::No, why)) => {
            note(job, record, "");
            ci_remote::forget_fault(job);
            Start::TurnedAway(why)
        }
        // nobody knows how it ends there, and nobody starts it a second time by himself
        Err((Begun::Maybe | Begun::NotKnown, why)) => {
            end_fault(job, &not_known(why), Status::Lost, None);
            Start::Ended
        }
    }
}

/// Whether the box may have every secret of `pack`, by the newest settings that this machine, the box and the machine with the owner key (it was asked
/// before the call) have. A box that follows newer ones than it hands over gets none. The answer of a box that may have them holds its keys.
async fn may_have(setup: &Setup, caller: &Caller, link: &Link, target: &Target) -> Result<Pong, String> {
    let pong = caller.ping(link).await?;
    // drop: only a line to print; a box with newer settings than the ones that came is refused below
    let _ = caller.sync(link, &pong).await;
    let applied = rights::applied(&setup.home, &target.id)?.ok_or(Refusal::Unreadable(refusal::Fault::NoNetwork))?;
    if let Some(version) = pong.about["rights"]["epoch"].as_u64().filter(|version| *version > applied.version) {
        return Err(Refusal::Withheld { version }.into());
    }
    let values = crate::secrets::unpack(&setup.secrets)?;
    applied.may_see_all(values.keys().map(String::as_str))?;
    Ok(pong)
}

/// Asks the box for the log of the job, and for its end, until it has them, or until the box has not answered for
/// `give_up` (then the follower ends with no answer).
async fn attach_until_ended(setup: &Setup, worker: &Result<Worker, String>, job: &Job, record: &mut Record, caller: &Caller, target: &Target, blob_store: &BlobStore) {
    let Some(code) = record.job.clone() else { return };
    let (mut wait, mut last_answer) = (FOLLOW_RETRY[0], Instant::now());
    loop {
        match attach_once(setup, worker, job, caller, target, blob_store, (&code, record.log_from), &mut last_answer).await {
            Ok(Attached::Renew) => wait = FOLLOW_RETRY[0],
            Ok(Attached::Ended(outcome)) => {
                // what a machine says that was taken out while it ran the job does not count
                let keeper = caller.ask_keeper(&target.member).await;
                match caller.member(target) {
                    Membership::Yes => {
                        note(job, record, &keeper.note(&target.name));
                        finish(worker, job, record, &outcome);
                    }
                    Membership::No => end_fault(job, &Fault::Lost(format!("{} was taken out of the network while it ran the job, so its result does not count", target.name)), Status::Lost, None),
                    Membership::NotKnown => end_fault(job, &Fault::Lost(format!("this machine cannot say whether {} is still in the network, so its result does not count", target.name)), Status::Lost, None),
                }
                return;
            }
            Err(Follow::Refused(why)) => {
                end_fault(job, &Fault::Lost(format!("{}: {why}", target.name)), Status::Failed, None);
                return;
            }
            Err(Follow::Broken(why)) => {
                if last_answer.elapsed() > setup.give_up {
                    let text = format!("{} did not answer for {} s ({why})", target.name, setup.give_up.as_secs());
                    if !ci_remote::is_one(job) {
                        note(job, record, &format!("{text}; `azci status {}` asks it again", job.code));
                        return;
                    }
                    note(job, record, &text);
                    // the run ends the job now: a written end keeps every later command from following it again
                    let last_ms = now_ms().saturating_sub(u64::try_from(last_answer.elapsed().as_millis()).unwrap_or(u64::MAX));
                    end_fault(job, &Fault::StoppedAnswering(Silent { machine: target.name.clone(), last_ms: Some(last_ms), began: HadBegun::Yes, why }), Status::Lost, None);
                    hear_late(setup, job, record, caller, target, &code).await;
                    return;
                }
                note(job, record, &format!("{} does not answer ({why}); asking again", target.name));
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(FOLLOW_RETRY[1]);
            }
        }
    }
}

/// Asks a box that stopped answering for its word about a job that has ended here without it. The end stays as it was written.
async fn hear_late(setup: &Setup, job: &Job, record: &mut Record, caller: &Caller, target: &Target, code: &str) {
    let (mut wait, began) = (FOLLOW_RETRY[0], Instant::now());
    while began.elapsed() < setup.late {
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(FOLLOW_RETRY[1]);
        // drop: it does not answer yet, or its answer broke off, and it is asked again
        let Ok(late) = late_word(setup, caller, target, code).await else { continue };
        end_note(job, &late.line(&target.name));
        record.late = Some(late);
        if let Err(why) = remote::write(job, record) {
            end_note(job, &format!("the record of the job: {why}"));
        }
        return;
    }
    end_note(job, &format!("{} said nothing about the job for {} more minutes, and it is not asked any more", target.name, setup.late.as_secs() / 60));
}

/// How the job is on a box that answers again. One that still runs is stopped: nobody waits for it, and a person may have started it a second time.
pub(super) async fn late_word(setup: &Setup, caller: &Caller, target: &Target, code: &str) -> Result<Late, String> {
    let link = caller.call(target).await?;
    let state = match client::job_state(&link, &setup.identity, code, now_s()).await {
        Ok(state) if state.status == JobStatus::Running => client::cancel_job(&link, &setup.identity, code, now_s()).await,
        other => other,
    };
    link.close();
    let at_ms = now_ms();
    let state = match state {
        Ok(state) => state,
        Err(Follow::Refused(_)) => return Ok(Late::NotKnown { at_ms }),
        Err(Follow::Broken(why)) => return Err(why),
    };
    let exit = state.exit.and_then(|exit| i32::try_from(exit).ok());
    Ok(match state.status {
        JobStatus::Running | JobStatus::Cancelled => Late::Stopped { at_ms },
        JobStatus::Passed => Late::Ended { status: Status::Passed, exit, at_ms },
        JobStatus::Partly => Late::Ended { status: Status::Partly, exit, at_ms },
        JobStatus::Failed => Late::Ended { status: Status::Failed, exit, at_ms },
        JobStatus::NotStarted => Late::Ended { status: Status::Failed, exit: Some(i32::from(end::NOT_RUN_EXIT)), at_ms },
        JobStatus::Lost => Late::Ended { status: Status::Lost, exit, at_ms },
        JobStatus::NotKnown => Late::NotKnown { at_ms },
    })
}

/// What came of one connection to the box.
#[must_use]
enum Attached {
    Ended(Outcome),
    /// The link is almost too old for another question, and the files of the job are asked for at its end: the next link goes on from the byte that is here.
    Renew,
}

/// One connection: the log from the byte this folder has (what was in the log before the job began there does not count), until the box says the job has ended. A cancel that is asked for goes
/// to the box over the same connection.
#[allow(clippy::too_many_arguments, reason = "the job, the two machines and what the loop around it keeps")]
async fn attach_once(setup: &Setup, worker: &Result<Worker, String>, job: &Job, caller: &Caller, target: &Target, blob_store: &BlobStore, (code, log_from): (&str, u64), last_answer: &mut Instant) -> Result<Attached, Follow> {
    let link = caller.call(target).await.map_err(|none| Follow::Broken(none.into()))?;
    let called = Instant::now();
    *last_answer = called;
    let mut log = fs::OpenOptions::new().create(true).append(true).open(job.log_path()).map_err(|e| Follow::Refused(format!("the log of the job: {e}")))?;
    let here = log.metadata().map_err(|e| Follow::Refused(format!("the log of the job: {e}")))?.len();
    let offset = here.saturating_sub(log_from);
    let work = job.work();
    let attaching = client::attach(&link, &setup.identity, blob_store, code, offset, Some(Results { to: &work, worker }), &mut log, now_s());
    tokio::pin!(attaching);
    let mut cancelled: Option<Instant> = None;
    let queued = job.queued_ms().unwrap_or_else(now_ms);
    let mut disk = crate::disk_guard::Watch::over(&job.dir);
    let outcome = loop {
        tokio::select! {
            outcome = &mut attaching => break outcome.map(Attached::Ended),
            () = tokio::time::sleep(Duration::from_millis(200)) => {
                // (a link that is gone says so itself, above)
                if !link.is_gone() && setup.renew_after.map_or_else(|| link.is_due(), |after| called.elapsed() >= after) {
                    break Ok(Attached::Renew);
                }
                if cancelled.is_none() && job.cancel_requested() {
                    cancelled = Some(Instant::now());
                    // drop: a cancel that did not get there is the error below, once the time for it is over
                    let _ = tokio::time::timeout(CANCEL_WAIT, client::cancel_job(&link, &setup.identity, code, now_s())).await;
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
    // a workflow job that ends here while the box is still there does not go on there without anybody who wants it
    if ci_remote::is_one(job) && cancelled.is_none() && matches!(outcome, Err(Follow::Refused(_))) {
        // drop: a box that does not hear it ends the job after its lease
        let _ = tokio::time::timeout(CANCEL_WAIT, client::cancel_job(&link, &setup.identity, code, now_s())).await;
    }
    link.close();
    // the box was there until now, however long the connection held: the time to give up is counted from here
    *last_answer = Instant::now();
    outcome
}

/// How a job reads here that ended on the box. It passed only when the box says so and every file is here (`missing`).
fn end_of(status: JobStatus, exit: Option<i32>, missing: &[String]) -> (Status, Option<i32>) {
    // no command that reads the code takes such an end for a pass
    let bad = exit.filter(|code| *code != 0);
    match status {
        JobStatus::Passed if missing.is_empty() => (Status::Passed, exit),
        JobStatus::Passed | JobStatus::Partly => (Status::Partly, bad.or(Some(i32::from(end::LEFT_OUT_EXIT)))),
        JobStatus::Failed => (Status::Failed, bad),
        JobStatus::Cancelled => (Status::Cancelled, bad),
        JobStatus::Lost => (Status::Lost, bad),
        // the code of a command that ran is another one
        JobStatus::NotStarted => (Status::Failed, Some(i32::from(end::NOT_RUN_EXIT))),
        JobStatus::Running | JobStatus::NotKnown => (Status::Failed, bad.or(Some(1))),
    }
}

/// The job has ended on the box: the state says how, after the files it wrote are here.
fn finish(worker: &Result<Worker, String>, job: &Job, record: &Record, outcome: &Outcome) {
    let mut missing = outcome.missing.clone();
    let mut left = Vec::new();
    if let Some(dir) = &record.out {
        missing.extend(copy_out(worker, job, Path::new(dir), &outcome.written));
    }
    for line in &missing {
        end_note(job, line);
    }
    let exit = outcome.exit.and_then(|exit| i32::try_from(exit).ok());
    // the answer to a workflow job is judged before the job reads as passed for anybody
    if ci_remote::is_one(job) && matches!(outcome.status, JobStatus::Passed | JobStatus::Partly | JobStatus::Failed) {
        match crate::ci_ask::judge(&crate::ci_ask::digest_of(&job.spec().command), outcome.status.word(), exit, &job.work()) {
            // an answer whose report cannot be read is a failure (`Answer::status`) and has nothing to name here
            Ok(answer) => left.extend(end::of_report(&answer.report).map_or_else(|_| Vec::new(), |verdict| verdict.left().to_vec())),
            Err(why) => {
                end_fault(job, &Fault::Lost(why), Status::Lost, None);
                return;
            }
        }
    }
    let (status, exit) = end_of(outcome.status, exit, &missing);
    if status == Status::Partly {
        left.extend(files_not_here(&missing));
        if left.is_empty() {
            left.push(files_left("the machine does not say what was left out".to_string()));
        }
        // before the state, as `azci job` does it: whoever sees the end finds the list
        if let Err(why) = job.note_left_out(&left) {
            end(job, Status::Failed, exit, Some(&format!("what is not here could not be written down: {why}")));
            return;
        }
    }
    if outcome.status == JobStatus::NotStarted {
        let mut state = job.state();
        state.printed = Printed::NotStarted(format!("it did not start on {}, and its log says why", record.node));
        // drop: the next write of the state says how the job ended, and it fails in the same way
        let _ = job.write_state(&state);
    }
    end(job, status, exit, None);
}

/// The files that did not come, for the list of what was left out.
fn files_not_here(missing: &[String]) -> Vec<Left> {
    let mut left: Vec<Left> = missing.iter().take(MOST_NAMED).cloned().map(files_left).collect();
    if missing.len() > MOST_NAMED {
        left.push(files_left(format!("{} more files, the log names them", missing.len() - MOST_NAMED)));
    }
    left
}

fn files_left(what: String) -> Left {
    Left { number: None, step: String::new(), cause: Cause::FilesNotHere, what, agreed: Agreed::No }
}

/// The files the job wrote, copied to the folder `--out` named; a line for each file that could not be, for example because a link stands on its way in that
/// folder. A link of the job is left in the work folder and named in the log: the file it points at is a file of this machine, and the copy would carry its
/// bytes into the folder. The `.git` of the job is left there as well, with one line for all of its files.
fn copy_out(worker: &Result<Worker, String>, job: &Job, dir: &Path, written: &[String]) -> Vec<String> {
    let work = job.work();
    let mut missing = Vec::new();
    let worker = match step_place::results_folder(dir, Whose::Person).and_then(|()| worker.clone()) {
        Ok(worker) => worker,
        Err(why) => return vec![why],
    };
    let (of_git, written): (Vec<&String>, Vec<&String>) = written.iter().partition(|name| step_place::names_git(name));
    if !of_git.is_empty() {
        end_note(job, &step_place::git_left_out(of_git.len()));
    }
    let mut names = Vec::new();
    for name in written {
        if step_place::link_on_the_way(&work, name).is_some() {
            end_note(job, &format!("{name}: a link stays in the work folder, its target is a file of this machine"));
            continue;
        }
        match fs::symlink_metadata(work.join(name)) {
            Ok(found) if found.is_file() => names.push(name.clone()),
            Ok(_) => {}
            Err(e) => missing.push(format!("{name}: {e}")),
        }
    }
    let lay = Lay { whose: Whose::Person, other: Other::Stays, at_fault: AtFault::GoesOn };
    let mut told = |tell: Tell| match tell {
        Tell::Entry | Tell::Found(_) | Tell::Name(_) => {}
        Tell::Note(line) => end_note(job, &line),
        Tell::Missing(line) => missing.push(line),
    };
    if let Err(why) = worker.copy_results(&work, dir, &names, lay, &mut told) {
        missing.push(why);
    }
    missing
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
