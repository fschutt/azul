//! `azci update NAME...` and `azci update --all`: the machine with the owner key lets the members update themselves, one after the other.
//!
//! The order ([`Ask::UpdateNow`]) is signed with the owner key and brings no program: the member takes the newest release that the owner signed, from any
//! member that holds it, as `azci update --apply` does there. So an order can at worst start an update to a newer signed release. It is for one member
//! and one network, of this moment, and counts once.
//!
//! ```text
//! envelope  {"v":1,"body":"<hex of the JSON below>","sig":"<hex of the signature set>"}   (domain azci-mesh-update-v1)
//! body      {"v":1,"net":"<id of the network>","to":"<id of the member>","run":"<word>","issued_ms":T}
//! ```
//!
//! The listener of the member starts a process of its own for it, because the listener is started again on the way. What came of it is asked for later
//! ([`Ask::UpdateAnswer`]).

use std::{path::Path, process::Stdio, time::Duration};

use azlin_update_flow::rollout::{Machines, Turnout};
use azul_crypto::sig::VerifyKeys;
use serde_json::{json, Value};

use super::{
    client::{Caller, Target},
    keys::{self, Owner, DOMAIN_UPDATE, MAX_SIG_BYTES},
    limits::SKEW_S,
    link::Talk,
    serve::Server,
    talk::{Ask, Said},
    util::{hex, s, unhex, Home},
};
use crate::{
    clock::now_ms,
    machine_update::{self, Files},
    node_bring::{self, Said as Answered},
};

/// How long an order is of this moment.
const VALID_MS: u64 = 600_000;
const SKEW_MS: u64 = SKEW_S * 1000;
const MAX_BODY_BYTES: usize = 4096;
/// The time of the last order that was taken, in the folder of the network.
static LAST: &str = "update-order";
const ANSWER_TIME: Duration = Duration::from_secs(30);

/// An order for one member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub net: String,
    pub to: String,
    pub run: String,
    pub issued_ms: u64,
}

impl Order {
    pub fn sign(&self, owner: &Owner) -> Result<Value, String> {
        let body = serde_json::to_vec(&json!({"v": 1, "net": self.net, "to": self.to, "run": self.run, "issued_ms": self.issued_ms})).map_err(s)?;
        let signature = owner.sign(DOMAIN_UPDATE, &body)?;
        Ok(json!({"v": 1, "body": hex(&body), "sig": hex(&signature)}))
    }

    /// Checks an order that this member (`me`, in the network `net` of `owner`) got at `now`; `last` is the time of the last one that it took.
    pub fn open(envelope: &Value, owner: &VerifyKeys, net: &str, me: &str, last: u64, now: u64) -> Result<Order, String> {
        if envelope.get("v").and_then(Value::as_u64) != Some(1) {
            return Err("the order is of a version that this azci cannot read".to_string());
        }
        let part = |key: &str, most: usize| envelope.get(key).and_then(Value::as_str).ok_or_else(|| format!("the order has no {key}")).and_then(|text| unhex(text, most));
        let (body, signature) = (part("body", MAX_BODY_BYTES)?, part("sig", MAX_SIG_BYTES)?);
        // this check comes first and the body is read after it
        keys::verify(owner, DOMAIN_UPDATE, &body, &signature)?;
        let body: Value = serde_json::from_slice(&body).map_err(s)?;
        let word = |key: &str| body.get(key).and_then(Value::as_str).map(ToString::to_string).ok_or_else(|| format!("the order has no {key}"));
        let issued_ms = body.get("issued_ms").and_then(Value::as_u64).ok_or("the order has no time")?;
        let order = Order { net: word("net")?, to: word("to")?, run: word("run")?, issued_ms };
        if body.get("v").and_then(Value::as_u64) != Some(1) {
            return Err("the order is of a version that this azci cannot read".to_string());
        }
        if order.net != net || order.to != me {
            return Err("the order is for another machine".to_string());
        }
        if !machine_update::is_run(&order.run) {
            return Err("the order has no good name".to_string());
        }
        if issued_ms > now.saturating_add(SKEW_MS) || now > issued_ms.saturating_add(VALID_MS) {
            return Err("the order is not of this moment: the clocks of the two machines differ, or it is old".to_string());
        }
        if issued_ms <= last {
            return Err("the order was taken already, or a later one was".to_string());
        }
        Ok(order)
    }
}

/// The time of the last order; a file that cannot be read is an error, so that no old order counts because of it.
fn last_order(home: &Home) -> Result<u64, String> {
    let file = home.dir.join(LAST);
    match std::fs::symlink_metadata(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(crate::fsio::io_error(&file, &e)),
        Ok(_) => {}
    }
    let bytes = crate::fsio::read_capped(&file, 64)?;
    String::from_utf8_lossy(&bytes).trim().parse().map_err(|_| format!("{} holds something else than a time", file.display()))
}

/// Takes an order: it is written down before anything begins, so it counts once also when the machine goes down.
fn take(home: &Home, envelope: &Value, owner: &VerifyKeys, net: &str, me: &str, now: u64) -> Result<Order, String> {
    // two links can bring one order at the same moment
    let lock = home.dir.join(format!("{LAST}.lock"));
    let _turn = crate::fsio::lock_file_for(&lock, Duration::from_secs(5))?.ok_or("another order is read now")?;
    let order = Order::open(envelope, owner, net, me, last_order(home)?, now)?;
    crate::fsio::write_private(&home.dir.join(LAST), format!("{}\n", order.issued_ms))?;
    Ok(order)
}

/// Takes an order when no update runs here. The one that runs keeps its answer file, and the owner's machine hears at once why nothing began. An update that
/// begins between this look and the start of ours is only heard of later.
fn accept(home: &Home, files: &Files, envelope: &Value, owner: &VerifyKeys, net: &str, me: &str, now: u64) -> Result<Order, String> {
    let order = take(home, envelope, owner, net, me, now)?;
    machine_update::turn(files).map_err(|why| why.to_string()).map(drop)?;
    Ok(order)
}

/// Starts the update in a process of its own: neither the end of this one nor its session ends it.
fn begin(program: &Path, run: &str) -> Result<(), String> {
    let mut command = std::process::Command::new(program);
    command.args([machine_update::TAKE_RELEASE, run]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    // SAFETY: setsid is safe between fork and exec, and touches no memory.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut command, || {
            libc::setsid(); // drop: it fails only for a leader of a group, which a new process is not
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(|e| format!("{}: {e}", program.display()))?;
    // the end is read from the file; this only takes the process off the list of the system
    std::thread::spawn(move || drop(child.wait())); // drop: its end is in the answer
    Ok(())
}

/// Answers [`Ask::UpdateNow`].
pub async fn answer_order(server: &Server, talk: &mut Talk, envelope: &Value) -> Result<(), String> {
    let (home, view, me, envelope) = (server.home.clone(), server.list()?, server.identity.id_text(), envelope.clone());
    let done = tokio::task::spawn_blocking(move || {
        let files = Files::of_this_process()?;
        let order = accept(&home, &files, &envelope, &view.owner, &view.id(), &me, now_ms())?;
        begin(&files.program, &order.run)
    })
    .await
    .map_err(s)?;
    let said = match done {
        Ok(()) => Said::UpdateBegun,
        Err(why) => Said::Refused { why },
    };
    talk.reply(&said, &[]).await.map_err(s)
}

/// Answers [`Ask::UpdateAnswer`]: what the last update of this machine left, as text.
pub async fn answer_state(talk: &mut Talk) -> Result<(), String> {
    let text = tokio::task::spawn_blocking(|| Files::of_this_process().map(|files| machine_update::kept_answer(&files))).await.map_err(s)??;
    talk.reply(&Said::UpdateAnswer { text: text.unwrap_or_default() }, &[]).await.map_err(s)
}

/// The members of an update, for the machine with the owner key.
pub struct Members<'a> {
    pub runtime: &'a tokio::runtime::Runtime,
    pub caller: &'a Caller,
    pub owner: &'a Owner,
    pub net: String,
    pub targets: &'a [Target],
    /// Says a line about a member.
    pub say: &'a mut dyn FnMut(&str, &str),
}

impl Members<'_> {
    fn target(&self, name: &str) -> Result<&Target, String> {
        self.targets.iter().find(|target| target.name == name).ok_or_else(|| format!("no member called {name:?}"))
    }

    fn ask(&self, name: &str, ask: &Ask) -> Result<Said, String> {
        let target = self.target(name)?;
        self.runtime.block_on(async {
            let link = self.caller.call(target).await?;
            let said = link.ask(ask, &[], 0, ANSWER_TIME).await;
            link.close();
            said.map(|(said, _)| said).map_err(Into::into)
        })
    }
}

/// How often a member that was updated is asked before the next one begins, and the time between.
const WATCH_ASKS: usize = 2;

impl Machines for Members<'_> {
    fn update(&mut self, name: &str) -> Turnout {
        let order = || {
            let order = Order { net: self.net.clone(), to: self.target(name)?.id.clone(), run: node_bring::new_run()?, issued_ms: now_ms() };
            Ok::<_, String>((order.sign(self.owner)?, order.run))
        };
        let (envelope, run) = match order() {
            Ok(order) => order,
            Err(why) => return Turnout::NotTried(why),
        };
        match self.ask(name, &Ask::UpdateNow { order: envelope }) {
            Ok(Said::UpdateBegun) => {}
            Ok(other) => return Turnout::NotTried(other.instead_of("an update")),
            // the order can have arrived: the member says it below
            Err(why) => (self.say)(name, &format!("the connection was lost: {why}")),
        }
        let mut ask = || match self.ask(name, &Ask::UpdateAnswer) {
            Ok(Said::UpdateAnswer { text }) => Some(text),
            Ok(_) | Err(_) => None,
        };
        match node_bring::settle(&run, Answered::Nothing, &mut ask, &mut || std::thread::sleep(node_bring::ASK_AGAIN)) {
            Answered::Done { notes } => {
                for note in notes {
                    (self.say)(name, &note);
                }
                Turnout::Updated
            }
            Answered::Current => Turnout::Current,
            Answered::Stayed(why) | Answered::NotBegun(why) => Turnout::NotTried(why),
            Answered::WentBack(why) => Turnout::Old(why),
            Answered::Open(why) => Turnout::Broken(why),
            Answered::Running => Turnout::NotKnown("its update still runs".to_string()),
            Answered::Nothing => Turnout::NotKnown("the connection was lost, and it does not say what came of it".to_string()),
        }
    }

    fn watch(&mut self, name: &str) -> Result<(), String> {
        for _ in 0..WATCH_ASKS {
            std::thread::sleep(node_bring::ASK_AGAIN);
            self.ask(name, &Ask::UpdateAnswer)?;
        }
        Ok(())
    }

    fn back(&mut self, _name: &str) -> Result<(), String> {
        Err("it does not answer any more: azci update --rollback on that machine puts the old azci back".to_string())
    }
}

#[cfg(test)]
#[path = "update_net_test.rs"]
mod tests;
