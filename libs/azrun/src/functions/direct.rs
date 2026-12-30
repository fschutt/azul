//! A program of the machine in the place of a sandbox: for the tests, and for `azrun serve --no-sandbox-for-tests`. It has the limits of the
//! pool (one call, the time, the memory) and none of a sandbox: it sees the files and the network of the machine.

use std::{
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Child, Command, Stdio},
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc, Mutex, PoisonError,
    },
    thread,
    time::Duration,
};

use super::{
    pool::{Cell, Ended, NoStart, Start},
    set::{Function, FunctionSet, Runtime},
};
use crate::{
    child,
    logs::Logs,
    room::{self, Spent},
    sys,
};

type Job = (Command, Sender<std::io::Result<Child>>);

/// Starts the words of [`Runtime::FromTools`]. The file of [`Runtime::OfTheSite`] is a script for the shell here.
pub struct Direct {
    // The system ends a process when the thread that started it is gone, so one thread that stays starts them all.
    jobs: Mutex<Sender<Job>>,
}

fn spawner(jobs: &Receiver<Job>) {
    for (mut command, answer) in jobs {
        let _ = answer.send(command.spawn());
    }
}

impl Direct {
    #[must_use]
    pub fn new() -> Direct {
        let (jobs, rest) = channel();
        crate::fault::begun("azrun", "the start of programs", thread::Builder::new().name("azrun-direct".to_string()).spawn(move || crate::fault::again("azrun", "the start of programs", &|| false, &mut || spawner(&rest))));
        Direct { jobs: Mutex::new(jobs) }
    }
}

impl Default for Direct {
    fn default() -> Direct {
        Direct::new()
    }
}

struct Program {
    child: Child,
    stream: UnixStream,
    settled_kib: u64,
    over: bool,
}

impl Start for Direct {
    fn start(&self, set: &Arc<FunctionSet>, _logs: &Arc<Logs>) -> Result<Box<dyn Cell>, NoStart> {
        let mut script = None;
        let (program, args, env) = match &set.runtime {
            Runtime::FromTools { command, .. } => {
                let (program, args) = command.split_first().ok_or_else(|| "a program without a sandbox needs its command".to_string())?;
                (program.clone(), args, set.variables()?)
            }
            Runtime::OfTheSite { module, .. } => ("/bin/sh".to_string(), script.insert([set.tree.join(module).display().to_string()]).as_slice(), Vec::new()),
        };
        let (ours, theirs) = UnixStream::pair().map_err(|error| format!("no pair of sockets: {error}"))?;
        let fd = |stream: &UnixStream| -> Result<Stdio, String> { Ok(Stdio::from(OwnedFd::from(stream.try_clone().map_err(|error| error.to_string())?))) };
        let mut command = Command::new(&program);
        command.args(args).env_clear().env("PATH", "/usr/local/bin:/usr/bin:/bin").envs(env).stdin(fd(&theirs)?).stdout(fd(&theirs)?).stderr(Stdio::null());
        if set.tree.is_dir() {
            command.current_dir(&set.tree);
        }
        sys::own_group(&mut command, None);
        let (answer, wait) = channel();
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner).send((command, answer)).map_err(|_| "no thread starts programs any more".to_string())?;
        let child = wait.recv().map_err(|_| "no thread starts programs any more".to_string())?.map_err(|error| format!("{program}: {error}"))?;
        Ok(Box::new(Program { child, stream: ours, settled_kib: 0, over: false }))
    }
}

impl Cell for Program {
    fn stream(&self) -> &UnixStream {
        &self.stream
    }

    fn grant(&mut self, _function: &Function) -> Result<(), String> {
        Ok(())
    }

    fn ended(&mut self) -> Option<Ended> {
        self.child.try_wait().ok().flatten().map(|status| Ended::ByItself(child::describe(Some(status))))
    }

    fn kill(&mut self) {
        if !self.over {
            self.over = true;
            sys::signal_group(self.child.id(), true);
            let _ = self.child.wait();
        }
    }

    fn grown_kib(&self) -> Option<u64> {
        child::rss_kib(self.child.id()).map(|now| now.saturating_sub(self.settled_kib))
    }

    fn spent(&self) -> Spent {
        match room::spent(self.child.id()) {
            // Without walls only programs of the person run who owns this computer. macOS does not say their time in a file, and nobody counts it there.
            Spent::Gone | Spent::NotKnown if cfg!(not(target_os = "linux")) => Spent::Known(Duration::ZERO),
            spent => spent,
        }
    }

    fn settled(&mut self) {
        self.settled_kib = child::rss_kib(self.child.id()).unwrap_or(0);
    }

    fn name(&self) -> String {
        self.child.id().to_string()
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.kill();
    }
}
