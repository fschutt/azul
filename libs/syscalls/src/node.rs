//! The filter that a program of our own puts on itself, before it reads the first byte from outside: the programs of a storage node ([`Node`]). `node.txt` has
//! the calls of each program and what each may be asked for. Everything else is refused with an error, and [`shut`] has the program write the number of the
//! call into its log. The error comes with a signal ([`TRAP`]); a thread that has this signal blocked ends with its program instead.
//!
//! The lists of [`crate::Who`] are for the programs of other people. Those have to allow what many programs may want; here every call was seen in our own.

use std::collections::BTreeMap;

use crate::{
    answer, begun,
    details::{jump, read, steps, Line},
    kernel, number_of, part_of, Machine, Step, EQUAL, NOT_ALLOWED, NOT_THERE, NO_SUCH_OPTION, NO_SUCH_REQUEST, NO_SUCH_SETTING, NO_SUCH_SOCKET, OPEN, REFUSED,
};

static LIST: &str = include_str!("node.txt");

/// `SECCOMP_RET_TRAP`: the kernel sends the thread the signal SIGSYS instead of making the call. The low 16 bits are the error that the call answers.
/// A thread that has SIGSYS blocked cannot answer, and the kernel ends the program. That is why the calls around which a C library blocks its signals are `quiet`.
pub const TRAP: u32 = 0x0003_0000;

/// A program of a storage node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Node {
    /// `azinit s3d`: it has the disks and speaks to the clients and to the other servers.
    Store,
    /// `azinit logship`: it sends the log to its database.
    Logs,
    /// `azinit door`: it speaks to strangers over QUIC and hands each question to the store. It opens nothing itself.
    Door,
    /// `azinit keys`: it has the secret keys of the server and signs what the store asks for. It opens the files of its own folder, and no connection.
    Keys,
    /// `azinit rows`: it reads the answers of the control service.
    Rows,
    /// `azinit copy`: it brings copies to a store outside and back.
    Copy,
    /// `azinit setup-door`: between the owner's computer and an order, on a server that was started from the ISO. It opens nothing itself.
    Installer,
    /// `azinit disk`: it asks one disk one question, for example for its label, and gives the answer to init. The disk was open when it started, and it opens nothing
    /// itself.
    Disks,
    /// `azinit order`: it checks the signature of one order of the operator to the machine and keeps on the system partition which ones there were. It opens the files
    /// of its own folder there, and no connection. init gives it the order and reads its answer.
    Orders,
    /// `azinit packet`: it reads one packet that init took from the network, for example the answer of a time server, and says in a few numbers what stands in it. The
    /// packet was there when it started, and it opens nothing itself.
    Packets,
}

impl Node {
    pub const ALL: [Node; 10] =
        [Node::Store, Node::Logs, Node::Door, Node::Keys, Node::Rows, Node::Copy, Node::Installer, Node::Disks, Node::Orders, Node::Packets];

    /// The word for it in the second column of node.txt.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Node::Store => "store",
            Node::Logs => "logs",
            Node::Door => "door",
            Node::Keys => "keys",
            Node::Rows => "rows",
            Node::Copy => "copy",
            Node::Installer => "installer",
            Node::Disks => "disks",
            Node::Orders => "orders",
            Node::Packets => "packets",
        }
    }

    /// Whether a line is for this program. `whose` is `all`, or words with commas between them: `store,logs`.
    fn is_in(self, whose: &str) -> bool {
        whose == "all" || whose.split(',').any(|word| word == self.word())
    }
}

/// The open calls of one program, each with what is asked of its arguments. `None`: a line cannot be read, and the call is closed.
fn open(node: Node) -> BTreeMap<&'static str, Option<Vec<Line>>> {
    let mut out: BTreeMap<&'static str, Option<Vec<Line>>> = BTreeMap::new();
    for line in part_of(LIST, "open") {
        let words: Vec<&'static str> = line.split(' ').collect();
        let [name, whose, rule @ ..] = words.as_slice() else { continue };
        if !node.is_in(whose) {
            continue;
        }
        let lines = out.entry(*name).or_insert_with(|| Some(Vec::new()));
        if rule.is_empty() {
            continue;
        }
        match (lines.as_mut(), read(rule)) {
            (Some(there), Some(line)) => there.push(line),
            (_, None) | (None, _) => *lines = None,
        }
    }
    out
}

/// The calls that are refused to one program without a line in the log.
fn quiet(node: Node) -> impl Iterator<Item = &'static str> {
    part_of(LIST, "quiet").filter_map(move |line| {
        let (name, whose) = line.split_once(' ').unwrap_or((line, "all"));
        node.is_in(whose).then_some(name)
    })
}

/// The error of a value that the list does not have: what a kernel says that does not know it.
fn error_of(name: &str) -> u32 {
    match name {
        "ioctl" => NO_SUCH_REQUEST,
        "getsockopt" | "setsockopt" => NO_SUCH_OPTION,
        "socket" | "socketpair" => NO_SUCH_SOCKET,
        "mmap" | "mprotect" => NOT_ALLOWED,
        "clone" | "prlimit64" | "recvfrom" | "recvmmsg" | "recvmsg" | "sendmsg" | "sendto" => REFUSED,
        _ => NO_SUCH_SETTING,
    }
}

/// The answer "refused, and say so" with the error of `word`.
fn said(word: u32) -> u32 {
    TRAP | word & 0xFFFF
}

/// The whole filter of one program.
#[must_use]
pub fn compiled(machine: Machine, node: Node) -> Vec<Step> {
    let mut out = begun(machine);
    let mut add = |name: &str, then: Vec<Step>| {
        // ARM64 has no `open`, for example
        if let Some(number) = number_of(name, machine) {
            out.extend([Step { code: EQUAL, yes: 1, no: 0, k: number }, jump(then.len())]);
            out.extend(then);
        }
    };
    for (name, lines) in open(node) {
        let mut then = match lines {
            Some(lines) => steps(&lines, &kernel::wide(name), said(error_of(name)), error_of(name)),
            None => vec![answer(said(NOT_THERE))],
        };
        then.push(answer(OPEN));
        add(name, then);
    }
    for name in quiet(node) {
        add(name, vec![answer(NOT_THERE)]);
    }
    out.push(answer(said(NOT_THERE)));
    out
}

#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
pub use crate::node_linux::{shut, NotShut, Step as ShutStep};

#[cfg(test)]
#[path = "node_test.rs"]
mod tests;
