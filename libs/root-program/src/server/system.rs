//! The programs and processes of the system that the orders use: `sshd`, `nft`, `systemctl` and the ones of apt.
//!
//! Each is started by its path with words of its own. No shell is between, so a word stays one word whatever is in it.

use std::{
    net::{IpAddr, Ipv4Addr, UdpSocket},
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_known::Read;
use azlin_orders::server::{
    processes::{self, Process, Signal},
    system_path, system_program,
};
use azlin_run_program::{End, Input};
use zeroize::Zeroizing;

/// How a program of the system answered.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answered {
    /// It ended with 0, and printed this.
    Well(String),
    /// It ended with another code.
    Badly,
    /// The server does not have it.
    NotThere,
    /// It did not start, took too long, or printed something that is no text.
    NoAnswer,
}

/// What a program of the system printed, with the code that it ended with. For one that says something with its code too.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    Code { code: i32, printed: String },
    /// The server does not have it.
    NotThere,
    /// It did not start, took too long, or printed something that is no text.
    NoAnswer,
}

impl From<Said> for Answered {
    fn from(said: Said) -> Answered {
        match said {
            Said::Code { code: 0, printed } => Answered::Well(printed),
            Said::Code { .. } => Answered::Badly,
            Said::NotThere => Answered::NotThere,
            Said::NoAnswer => Answered::NoAnswer,
        }
    }
}

pub trait System {
    /// Where the program is.
    fn path(&self, program: &str) -> Read<PathBuf>;
    /// Runs it with these words and this input, for `time` at the most.
    fn said(&self, program: &str, words: &[&str], input: Input, time: Duration) -> Said;

    /// As [`System::said`], for a program whose code says only whether it went well.
    fn run(&self, program: &str, words: &[&str], input: &str, time: Duration) -> Answered {
        self.said(program, words, Input::Bytes(Zeroizing::new(input.as_bytes().to_vec())), time).into()
    }

    /// Runs it without an input. All programs here answer at once.
    fn ask(&self, program: &str, words: &[&str]) -> Answered {
        self.run(program, words, "", Duration::from_secs(60))
    }

    /// Tells a process to end. `proc` is `/proc`. [`Read::NotThere`] when it has ended already.
    fn end(&self, proc: &Path, process: &Process, signal: Signal) -> Read<()> {
        processes::end(proc, process, signal)
    }

    /// The address with which the server talks to others.
    fn own_address(&self) -> Option<Ipv4Addr> {
        // the kernel picks it when the other end is named, and nothing is sent. Any address outside of the own network will do: this one is
        // kept free for examples (RFC 5737), so it belongs to nobody
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        socket.connect((Ipv4Addr::new(192, 0, 2, 1), 53)).ok()?;
        match socket.local_addr().ok()?.ip() {
            IpAddr::V4(address) => Some(address),
            IpAddr::V6(_) => None,
        }
    }

    /// Lets time go by, for a program that needs a moment to end.
    fn wait(&self, time: Duration) {
        std::thread::sleep(time);
    }
}

/// Runs a program with an account that systemd makes for it and that is gone afterwards. It owns nothing on this server, so it can do little with what it
/// reads. It is ended after `time`.
pub fn as_nobody(system: &dyn System, words: &[&str], input: Input, time: Duration) -> Said {
    let most = format!("--property=RuntimeMaxSec={}", time.as_secs());
    let as_service = [
        "--wait",
        "--collect",
        "--quiet",
        "--pipe",
        "--property=DynamicUser=yes",
        most.as_str(),
        "--property=NoNewPrivileges=yes",
        "--property=CapabilityBoundingSet=",
        "--property=ProtectHome=yes",
        "--",
    ];
    // systemd ends it, and says so in a moment
    system.said("systemd-run", &[&as_service[..], words].concat(), input, time + Duration::from_secs(10))
}

/// Runs a program that writes the list of the accounts, or gives a folder away. It runs as a service of its own, because this process has given up the
/// rights for that.
pub fn as_service<N>(system: &dyn System, words: &[&str], or: N) -> Result<(), N> {
    match system.ask("systemd-run", &[&["--wait", "--collect", "--quiet", "--pipe", "--"][..], words].concat()) {
        Answered::Well(_) => Ok(()),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(or),
    }
}

/// The server that the program runs on.
pub struct Real;

impl System for Real {
    fn path(&self, program: &str) -> Read<PathBuf> {
        system_path(program)
    }

    fn said(&self, program: &str, words: &[&str], input: Input, time: Duration) -> Said {
        let run = match system_program(program, words, time) {
            Read::Known(run) => run,
            Read::NotThere => return Said::NotThere,
            Read::NotKnown(_) => return Said::NoAnswer,
        };
        let Ok(ran) = run.input(input).run() else { return Said::NoAnswer };
        let code = match ran.end {
            End::Code(code) => code,
            End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => return Said::NoAnswer,
        };
        match ran.out.whole().map(|printed| String::from_utf8(printed.to_vec())) {
            Ok(Ok(printed)) => Said::Code { code, printed },
            // the code already says that it did not work
            Ok(Err(_)) | Err(_) if code != 0 => Said::Code { code, printed: String::new() },
            Ok(Err(_)) | Err(_) => Said::NoAnswer,
        }
    }
}

#[cfg(test)]
impl From<Answered> for Said {
    fn from(answered: Answered) -> Said {
        match answered {
            Answered::Well(printed) => Said::Code { code: 0, printed },
            Answered::Badly => Said::Code { code: 1, printed: String::new() },
            Answered::NotThere => Said::NotThere,
            Answered::NoAnswer => Said::NoAnswer,
        }
    }
}

/// The input of a program in a test, which is a text or nothing.
#[cfg(test)]
pub fn text_of(input: &Input) -> &str {
    match input {
        Input::Closed => "",
        Input::Bytes(bytes) => std::str::from_utf8(bytes).unwrap(),
        other => panic!("{other:?}"),
    }
}
