//! A question to the machines that were added over ssh: does each one answer, and how many jobs run there. A list of machines asks nobody
//! by itself; AzWorkspace asks when a person presses "Check now".

use std::{
    path::Path,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use azworkspace_core::{
    ssh::{SshTransport, Target},
    words::Words,
};

use crate::{clock, install, job::Store, node, update};

/// How long one machine may take to answer.
const ASK_S: u64 = 20;
/// How many machines are asked at once.
const AT_ONCE: usize = 8;
/// What stands in front of the number of jobs in the answer.
const RUNNING: &str = "AZ-RUNNING=";

/// What a machine said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// It answers and runs this many jobs (none: its azci does not say how many).
    Answers(Option<u32>),
    /// It cannot be reached.
    Silent,
    /// Nobody confirmed its host key here yet, so nothing was sent.
    Unconfirmed,
    /// It was not asked, or it answered something else: why.
    Not(Words),
}

fn script() -> String {
    let azci = install::THERE_BIN;
    format!("set -e\n{azci} __facts\nif N=$({azci} __running 2>/dev/null); then printf '%s%s\\n' '{RUNNING}' \"$N\"; fi\n")
}

fn one(ssh: &dyn SshTransport, target: &Target) -> (Asked, Option<String>) {
    let out = match ssh.run(target, &script(), Duration::from_secs(ASK_S)) {
        Ok(out) => out,
        Err(words) => {
            let silent = matches!(words.key.as_str(), "azworkspace-ssh-unreachable" | "azworkspace-ssh-timeout" | "azworkspace-ssh-refused" | "azworkspace-ssh-no-such-host");
            return (if silent { Asked::Silent } else { Asked::Not(words) }, None);
        }
    };
    if out.code != 0 {
        return (Asked::Not(Words::new("azworkspace-mesh-asked-no-azci")), None);
    }
    let running = out.stdout.lines().find_map(|line| line.strip_prefix(RUNNING)).and_then(|n| n.trim().parse().ok());
    (Asked::Answers(running), Some(out.stdout))
}

/// Asks each of `names` over ssh, several at once, and keeps what they say about their version. `transport` gives the way to a machine
/// (its key), or why there is none. The answers come in the order of the names.
pub fn ask(store_root: &Path, names: &[String], transport: &(dyn Fn(&node::Node) -> Result<std::sync::Arc<dyn SshTransport>, Words> + Sync)) -> Vec<(String, Asked)> {
    let store = Store { root: store_root.to_path_buf() };
    let known_hosts = store_root.join("known_hosts");
    let answers: Mutex<Vec<Option<(Asked, Option<String>)>>> = Mutex::new(names.iter().map(|_| None).collect());
    let next = Mutex::new(0usize);
    let take = || {
        let mut at = next.lock().unwrap_or_else(PoisonError::into_inner);
        let mine = *at;
        *at += 1;
        (mine < names.len()).then_some(mine)
    };
    std::thread::scope(|scope| {
        for _ in 0..names.len().min(AT_ONCE) {
            scope.spawn(|| {
                while let Some(at) = take() {
                    let answer = match install::node_and_target(&store, &names[at], &known_hosts) {
                        Err(why) => (Asked::Not(Words::new("azworkspace-mesh-failed").arg("why", why)), None),
                        Ok((node, _)) if node::pins_for(store_root, &node.login, node.port).is_none() => (Asked::Unconfirmed, None),
                        Ok((node, target)) => transport(&node).map_or_else(|why| (Asked::Not(why), None), |ssh| one(ssh.as_ref(), &target)),
                    };
                    answers.lock().unwrap_or_else(PoisonError::into_inner)[at] = Some(answer);
                }
            });
        }
    });
    let answers = answers.into_inner().unwrap_or_else(PoisonError::into_inner);
    let mut told = Vec::new();
    let mut reads = Vec::new();
    for (name, answer) in names.iter().zip(answers) {
        let (asked, facts) = answer.unwrap_or_else(|| (Asked::Not(Words::new("azworkspace-mesh-failed")), None));
        if let Some(facts) = facts {
            reads.push((name.clone(), facts));
        }
        told.push((name.clone(), asked));
    }
    update::record(&store, &reads, clock::now_ms());
    told
}

#[cfg(test)]
#[path = "install_ask_test.rs"]
mod tests;
