//! Runs the scripts of this library on the computer that this program runs on. The update of a mail server works this way: a program on the server does
//! it, so it goes on when the connection to the person's computer breaks ([`crate::mail_update`]).

use std::time::Duration;

use azlin_run_program::{Cap, End, Env, Input, Output as Kept, Program, Rest, Run, Time, Zeroizing, NETWORK, SYSTEM};

use crate::{
    limits::Limits,
    ssh::{plain_lines, HostKey, LetIn, Output, SshTransport, Target},
    words::{Outcome, Words},
};

/// The shell of this computer. A script goes to the standard input of `sh -s`, as it does over SSH, so a password in it stands in no list of processes.
#[derive(Clone, Copy, Debug)]
pub struct ThisMachine {
    /// The most bytes that are kept of what a script prints, for each of its two outputs.
    most: usize,
}

impl ThisMachine {
    #[must_use]
    pub fn new(limits: &Limits) -> ThisMachine {
        ThisMachine { most: limits.command_output_bytes }
    }
}

impl SshTransport for ThisMachine {
    /// There is no connection, so there is no key of a host.
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        let ran = Run::new(Program::on_path("sh"), ["-s"], Env::ours(&[SYSTEM, NETWORK]), Time::AtMost(timeout))
            .plain_words()
            .input(Input::Bytes(Zeroizing::new(script.as_bytes().to_vec())))
            .out(Kept::Kept(Cap::first(self.most)))
            .err(Kept::Kept(Cap::last(self.most)))
            .run()
            .map_err(|why| Words::new("azworkspace-machine-no-shell").arg("detail", why))?;
        let code = match ran.end {
            End::Code(code) => code,
            End::OverTime(time) => return Err(Words::new("azworkspace-machine-late").arg("seconds", time.as_secs())),
            End::Signal(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => return Err(Words::new("azworkspace-machine-ended").arg("how", ran.end)),
        };
        let truncated = [&ran.out, &ran.err].into_iter().any(|printed| match printed.rest {
            Rest::Complete => false,
            Rest::Dropped(_) | Rest::StillOpen { .. } | Rest::Broken(_) => true,
        });
        Ok(Output { code, stdout: plain_lines(&ran.out.text()), stderr: plain_lines(&ran.err.text()), truncated, kex: None, let_in: LetIn::default() })
    }
}

#[cfg(all(test, unix))]
#[path = "this_machine_test.rs"]
mod tests;
