//! The small site of the runner, with which it proves itself before the crossing ([`crate::users`]).
//!
//! It is a site like all others: the engine starts it behind the walls, as a user of the range, and asks for its start page. When the page comes, the range,
//! the filter of the system calls, Landlock and the engine work together on this server. Its folder is `HOME/trial`, and all of it goes away at the end.
//!
//! Its program is a module of WebAssembly of a few hundred bytes, which is put together here ([`program`]). It listens on the port of its first word and
//! answers each connection with `ok`. So the trial needs no package of a runtime, which the server may not have yet.

use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::Arc,
    time::Duration,
};

use azlin_sdt::{
    limits::Limits as SdtLimits,
    pack::AZPROXY_VERSION,
    sitemeta::{self, Mode as SdtMode, Options},
};

use crate::{
    gate::Gate,
    instance::{Context, Instance, SiteShared},
    logs::Logs,
    mounts::{self, make_private_dir},
    plan::{Announce, Mode, Plan},
};

/// Its name. A name that ends with `invalid` never belongs to anybody (RFC 2606), so no real site has it.
static SITE: &str = "trial.azrun.invalid";
static FOLDER: &str = "trial";
/// How long the start page may take. The engine compiles the program first.
const LONGEST: Duration = Duration::from_secs(60);

static TEXT: &str = r#"format = 2
[site]
name = "azrun"
hosts = ["trial.azrun.invalid"]
kind = "wasix"
[run]
module = "files/start.wasm"
command = ["start", "${PORT}"]
workdir = "/app"
limits = { memory_mb = 256, start_seconds = 60 }
[[run.mount]]
guest = "/app"
from = "tree"
[health]
path = "/"
expect = [200]
wait_seconds = 60
interval_seconds = 5
fail_after = 2
"#;

/// Starts the small site, waits for its start page and ends it again.
///
/// # Errors
///
/// A sentence with what did not work.
pub fn run(ctx: &Arc<Context>) -> Result<(), String> {
    // a trial that was stopped in the middle left its folders here
    cleared(ctx)?;
    let done = plan(ctx).and_then(|plan| starts(plan, ctx));
    let gone = cleared(ctx);
    done.and(gone).map_err(|why| format!("the small site with which azrun tries its users, its walls and its engine: {why}"))
}

fn plan(ctx: &Context) -> Result<Plan, String> {
    let dir = ctx.home.join(FOLDER);
    let tree = dir.join("tree");
    let file = tree.join("start.wasm");
    let wrong = |error: io::Error| format!("{}: {error}", dir.display());
    make_private_dir(&tree).map_err(wrong)?;
    fs::write(&file, program()).map_err(wrong)?;
    // for the group of the runner, in which each app is: the files of a version lie there in the same way
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).map_err(wrong)?;
    let meta = sitemeta::parse(TEXT, &Options { mode: SdtMode::Author, program_version: AZPROXY_VERSION.to_string() }, &SdtLimits::default()).map_err(|error| error.to_string())?;
    let call = Announce { site: SITE.to_string(), version: 1, dir, mode: Mode::Candidate, secrets: Vec::new(), relay: None, outside: None, apart: false };
    let mut plan = Plan::from_meta(&call, &meta)?;
    plan.user = ctx.users.of_the_trial();
    Ok(plan)
}

/// Whether the app of this plan gives its start page. It is ended again in each case.
fn starts(plan: Plan, ctx: &Arc<Context>) -> Result<(), String> {
    let shared = Arc::new(SiteShared::new(Logs::open(None, &ctx.limits), Gate::new(1)));
    let mounts = mounts::prepare(&ctx.home, &plan, false, ctx.limits.quota_walk_entries)?;
    let instance = Instance::start(plan, ctx, &shared, mounts)?;
    let ready = instance.wait_ready(LONGEST);
    instance.stop();
    if !instance.wait_ended(Duration::from_secs(ctx.limits.kill_after_seconds + 5)) {
        return Err("it does not end".to_string());
    }
    ready.map_err(|why| {
        let said = shared.logs.tail(3).join(" / ");
        if said.is_empty() { why } else { format!("{why} ({said})") }
    })
}

fn cleared(ctx: &Context) -> Result<(), String> {
    let gone = |path: &Path| match fs::remove_dir_all(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(format!("{}: {error}", path.display())),
        _ => Ok(()),
    };
    let run_dir = mounts::run_dir(&ctx.home, SITE, 1);
    for folder in [mounts::own(&run_dir), mounts::given(&run_dir)] {
        ctx.users.of_the_trial().remove(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    gone(&ctx.home.join("apps").join(SITE))?;
    gone(&ctx.home.join(FOLDER))
}

/// The program of the small site, as the bytes of a module of WebAssembly.
///
/// In words: read the port from the first word of the line; open a socket on 127.0.0.1 at this port; then again and again take a connection, read once,
/// answer, and close it. A call that fails ends the program with the number of the step.
fn program() -> Vec<u8> {
    use wasm::{call, get, i32, load, load_byte, put, store_short, ADD, BREAK_IF, BREAK_OUT, END, EQUALS_ZERO, IF, LOOP, BLOCK, MULTIPLY, SUBTRACT, DROP};
    // where things lie in the memory of the program
    const COUNT: u32 = 0;
    const SIZE: u32 = 4;
    const WORDS: u32 = 16;
    const LINE: u32 = 64;
    const ADDRESS: u32 = 2000;
    const EAR: u32 = 2100;
    const VISITOR: u32 = 2104;
    const FROM: u32 = 2108;
    const TO_READ: u32 = 2200;
    const TO_SEND: u32 = 2208;
    const MOVED: u32 = 2216;
    const FLAGS: u32 = 2220;
    const ANSWER: u32 = 2300;
    const ASKED: u32 = 3000;
    static PAGE: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
    // the two numbers that the program keeps: where it reads in the line, and the port so far
    let (at, port) = (0, 1);
    let calls: [(&str, &str, u32); 10] = [
        ("wasi_snapshot_preview1", "args_sizes_get", 2),
        ("wasi_snapshot_preview1", "args_get", 2),
        ("wasix_32v1", "sock_open", 4),
        ("wasix_32v1", "sock_bind", 2),
        ("wasix_32v1", "sock_listen", 2),
        ("wasix_32v1", "sock_accept_v2", 4),
        ("wasix_32v1", "sock_recv", 6),
        ("wasix_32v1", "sock_send", 5),
        ("wasi_snapshot_preview1", "fd_close", 1),
        ("wasi_snapshot_preview1", "proc_exit", 1),
    ];
    let [sizes, line, open, bind, listen, accept, receive, send, close, exit] = std::array::from_fn(|number| number as u32);
    let numbers = |list: &[u32]| list.iter().flat_map(|number| i32(*number)).collect::<Vec<u8>>();
    // ends the program with `step` when the call gives an error
    let or_end = |asked: Vec<u8>, step: u32| [asked, IF.to_vec(), i32(step), call(exit), END.to_vec()].concat();
    let code = [
        or_end([numbers(&[COUNT, SIZE]), call(sizes)].concat(), 1),
        or_end([numbers(&[WORDS, LINE]), call(line)].concat(), 2),
        // the second word: the first one is the name of the program
        [load(WORDS + 4), put(at)].concat(),
        [BLOCK, LOOP].concat(),
        [get(at), load_byte(), EQUALS_ZERO.to_vec(), BREAK_OUT.to_vec()].concat(),
        [get(port), i32(10), MULTIPLY.to_vec(), get(at), load_byte(), ADD.to_vec(), i32(48), SUBTRACT.to_vec(), put(port)].concat(),
        [get(at), i32(1), ADD.to_vec(), put(at)].concat(),
        [i32(1), BREAK_IF.to_vec(), END.to_vec(), END.to_vec()].concat(),
        [i32(ADDRESS + 2), get(port), store_short()].concat(),
        // IPv4, a stream, TCP
        or_end([numbers(&[1, 1, 6, EAR]), call(open)].concat(), 3),
        or_end([load(EAR), i32(ADDRESS), call(bind)].concat(), 4),
        or_end([load(EAR), i32(16), call(listen)].concat(), 5),
        LOOP.to_vec(),
        or_end([load(EAR), numbers(&[0, VISITOR, FROM]), call(accept)].concat(), 6),
        // a visitor who goes away in the middle is no fault of the program
        [load(VISITOR), numbers(&[TO_READ, 1, 0, MOVED, FLAGS]), call(receive), DROP.to_vec()].concat(),
        [load(VISITOR), numbers(&[TO_SEND, 1, 0, MOVED]), call(send), DROP.to_vec()].concat(),
        [load(VISITOR), call(close), DROP.to_vec()].concat(),
        [i32(1), BREAK_IF.to_vec(), END.to_vec()].concat(),
    ]
    .concat();
    let short = |number: u32| number.to_le_bytes().to_vec();
    let data = [
        // the kind of the address (IPv4), the port, which is filled in, and 127.0.0.1
        (ADDRESS, vec![1, 0, 0, 0, 127, 0, 0, 1]),
        (TO_READ, [short(ASKED), short(2048)].concat()),
        (TO_SEND, [short(ANSWER), short(PAGE.len() as u32)].concat()),
        (ANSWER, PAGE.to_vec()),
    ];
    wasm::module(&calls, 2, &code, &data)
}

/// The few parts of the format of WebAssembly that [`program`] needs (<https://webassembly.github.io/spec/core/binary/>).
mod wasm {
    pub static BLOCK: &[u8] = &[0x02, 0x40];
    pub static LOOP: &[u8] = &[0x03, 0x40];
    pub static IF: &[u8] = &[0x04, 0x40];
    pub static END: &[u8] = &[0x0B];
    /// To the begin of the loop, when the number is not 0.
    pub static BREAK_IF: &[u8] = &[0x0D, 0x00];
    /// Out of the loop and of the block around it, when the number is not 0.
    pub static BREAK_OUT: &[u8] = &[0x0D, 0x01];
    pub static DROP: &[u8] = &[0x1A];
    pub static EQUALS_ZERO: &[u8] = &[0x45];
    pub static ADD: &[u8] = &[0x6A];
    pub static SUBTRACT: &[u8] = &[0x6B];
    pub static MULTIPLY: &[u8] = &[0x6C];
    const NUMBER: u8 = 0x7F;

    /// A number without a sign, seven bits in each byte.
    pub fn number(mut value: u32) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let part = (value & 0x7F) as u8;
            value >>= 7;
            if value == 0 {
                out.push(part);
                return out;
            }
            out.push(part | 0x80);
        }
    }

    /// Puts a number on the stack. It is written with a sign, so a part whose highest bit is set gets one more byte.
    pub fn i32(value: u32) -> Vec<u8> {
        let mut out = vec![0x41];
        out.append(&mut number(value));
        if let Some(last) = out.last_mut().filter(|last| **last & 0x40 != 0) {
            *last |= 0x80;
            out.push(0);
        }
        out
    }

    pub fn call(which: u32) -> Vec<u8> {
        [vec![0x10], number(which)].concat()
    }

    pub fn get(local: u32) -> Vec<u8> {
        [vec![0x20], number(local)].concat()
    }

    pub fn put(local: u32) -> Vec<u8> {
        [vec![0x21], number(local)].concat()
    }

    /// The four bytes at `at`.
    pub fn load(at: u32) -> Vec<u8> {
        [i32(at), vec![0x28, 2, 0]].concat()
    }

    /// The byte at the place on the stack.
    pub fn load_byte() -> Vec<u8> {
        vec![0x2D, 0, 0]
    }

    /// Two bytes to the place on the stack.
    pub fn store_short() -> Vec<u8> {
        vec![0x3B, 1, 0]
    }

    fn many(items: &[Vec<u8>]) -> Vec<u8> {
        [number(items.len() as u32), items.concat()].concat()
    }

    fn sized(bytes: Vec<u8>) -> Vec<u8> {
        [number(bytes.len() as u32), bytes].concat()
    }

    /// A module with one function, `_start`, that has `locals` numbers of its own. `calls` are the functions of the system that it uses: the group, the name
    /// and how many numbers it takes. Each gives one number, but for `proc_exit`.
    pub fn module(calls: &[(&str, &str, u32)], locals: u32, code: &[u8], data: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let gives = |name: &str| if name == "proc_exit" { vec![] } else { vec![vec![NUMBER]] };
        let mut types: Vec<Vec<u8>> = calls.iter().map(|(_, name, takes)| [vec![0x60], many(&vec![vec![NUMBER]; *takes as usize]), many(&gives(name))].concat()).collect();
        types.push(vec![0x60, 0, 0]);
        let text = |text: &str| sized(text.as_bytes().to_vec());
        let imports: Vec<Vec<u8>> = calls.iter().zip(0u32..).map(|((group, name, _), which)| [text(group), text(name), vec![0], number(which)].concat()).collect();
        let start = number(calls.len() as u32);
        let body = [many(&[[number(locals), vec![NUMBER]].concat()]), code.to_vec(), END.to_vec()].concat();
        let data: Vec<Vec<u8>> = data.iter().map(|(at, bytes)| [vec![0], i32(*at), END.to_vec(), sized(bytes.clone())].concat()).collect();
        let parts = [
            (1u8, many(&types)),
            (2, many(&imports)),
            (3, many(&[start.clone()])),
            // one page of memory, at most 16
            (5, many(&[vec![1, 1, 16]])),
            (7, many(&[[text("memory"), vec![2, 0]].concat(), [text("_start"), vec![0], start].concat()])),
            (10, many(&[sized(body)])),
            (11, many(&data)),
        ];
        let mut out = b"\0asm\x01\0\0\0".to_vec();
        for (kind, part) in parts {
            out.push(kind);
            out.append(&mut sized(part));
        }
        out
    }
}

#[cfg(test)]
#[path = "trial_test.rs"]
mod tests;
