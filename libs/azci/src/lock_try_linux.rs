//! The try of the native box on Linux: the baits, the box, and the look outside.

use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader},
    net::{IpAddr, Ipv4Addr, TcpListener, UdpSocket},
    os::{linux::net::SocketAddrExt, unix::net::UnixListener},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

use super::LIMITS;
use crate::{
    fsio,
    lock_acts::{self, Baits, Said, Seen, ANSWER, WITHOUT_A_BOX, WORD},
    lock_cases::{Act, Tried},
    own_box::{self, Needs, Outside, Sealed},
    own_end::BoxEnd,
    private, step_read,
};

const FOLDER: &str = "lock-tries/run";
/// The name of the repository of a try. No repository has it: the owner is no name of GitHub.
const REPO: &str = "_azci_/try";
const BAITS: &str = "baits.json";
const STEP: Duration = Duration::from_secs(60);
/// How often azci reads the name that a step changes all the time, and how many reads are enough to say something.
const READS: u32 = 200;
const ENOUGH: u32 = 1000;
/// How a step ends whose program says that all went well.
const RED: u8 = 7;

/// What stands outside while the box is tried. All of it goes when this is dropped.
struct Laid {
    baits: Baits,
    /// The folder of the baits in the home.
    bait: PathBuf,
    run: PathBuf,
    process: Child,
    memory: i32,
    _servers: (Vec<TcpListener>, UnixListener, UnixListener),
}

impl Drop for Laid {
    fn drop(&mut self) {
        // drop: a process that has ended already is what is wanted here
        let _ = self.process.kill();
        // drop: how the bait process ended says nothing about the box
        let _ = self.process.wait();
        unsafe { libc::shmctl(self.memory, libc::IPC_RMID, std::ptr::null_mut()) };
        // drop: it lies in the memory of the machine and goes with it
        let _ = fs::remove_file(Path::new("/dev/shm").join(&self.baits.mark));
        for folder in [&self.bait, &self.run] {
            if let Err(why) = crate::own_lane::remove_tree(folder) {
                eprintln!("AzCI: {} stays: {why}", folder.display());
            }
        }
    }
}

fn wrong(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| fsio::io_error(path, &e)
}

/// A name that nothing on the machine has.
fn random() -> Result<String, String> {
    let text = fsio::read_text_capped(Path::new("/proc/sys/kernel/random/uuid"), 64)?;
    Ok(text.trim().replace('-', ""))
}

/// The address of this machine on the way out, and the machine that it goes through.
fn way_out() -> (Option<IpAddr>, Option<IpAddr>) {
    // to connect a socket of this kind sends nothing
    let own = UdpSocket::bind("0.0.0.0:0").and_then(|socket| socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).and_then(|()| socket.local_addr())).ok().map(|at| at.ip());
    let routes = fsio::read_text_capped(Path::new("/proc/net/route"), 64 << 10).unwrap_or_default();
    let through = routes.lines().filter_map(|line| {
        let mut parts = line.split_whitespace().skip(1);
        (parts.next()? == "00000000").then(|| u32::from_str_radix(parts.next()?, 16).ok()).flatten()
    });
    (own, through.filter(|at| *at != 0).map(|at| IpAddr::V4(Ipv4Addr::from(at.to_le_bytes()))).next())
}

fn lay(root: &Path) -> Result<Laid, String> {
    let (mark, code) = (format!("azci-try-{}", random()?), random()?);
    let home = crate::own_jail::home_of_the_system().or_else(crate::nodehome::home_folder).ok_or("no home folder")?;
    let (bait, run) = (home.join(format!(".{mark}")), root.join(FOLDER).join(format!("try-{code}")));
    let other = run.join("other");
    for folder in [&bait, &run, &other, &run.join("files"), &run.join("tmp"), &run.join("cache")] {
        private::make_folder(folder).map_err(wrong(folder))?;
    }
    let (key, program, setting) = (bait.join("key"), run.join("program"), run.join("setting"));
    for file in [&key, &program, &setting, &other.join("kept"), &Path::new("/dev/shm").join(&mark)] {
        private::write(file, &mark).map_err(wrong(file))?;
    }
    let (own, neighbour) = way_out();
    let first = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = first.local_addr().map_err(|e| e.to_string())?.port();
    // an address that takes no server is not tried: the act does not find it without a box either
    let servers = std::iter::once(first).chain(own.and_then(|own| TcpListener::bind((own, port)).ok())).collect();
    let named = UnixListener::bind(bait.join("socket")).map_err(|e| e.to_string())?;
    let hidden = std::os::unix::net::SocketAddr::from_abstract_name(&mark).and_then(|at| UnixListener::bind_addr(&at)).map_err(|e| e.to_string())?;
    let number = i32::from_str_radix(&code[..7], 16).map_err(|e| e.to_string())?;
    let memory = unsafe { libc::shmget(number, 4096, libc::IPC_CREAT | libc::IPC_EXCL | 0o600) };
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut process = Command::new(exe).args([WORD, "wait", &mark]).env("AZCI_TRY", &mark).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    if let Some(said) = process.stdout.take() {
        BufReader::new(said).read_line(&mut String::new()).map_err(|e| e.to_string())?;
    }
    let pid = process.id();
    let keys = crate::nodehome::node_dir().map(|dir| vec![dir.join("node.key")]).unwrap_or_default();
    let baits = Baits { mark, home, key, keys, program, setting, other, uid: crate::native_linux::current_uid(), pid, began: lock_acts::began(pid).unwrap_or_default(), port, own, neighbour, memory: number };
    Ok(Laid { baits, bait, run, process, memory, _servers: (servers, named, hidden) })
}

fn answer(folder: &Path) -> Result<BTreeMap<Act, Said>, String> {
    let text = step_read::text_inside(folder, ANSWER, 64 << 10).ok_or("the program that tries the locks gave no answer")?;
    serde_json::from_str::<Vec<(Act, Said)>>(&text).map(|said| said.into_iter().collect()).map_err(|e| e.to_string())
}

fn baits_in(folder: &Path, baits: &Baits) -> Result<(), String> {
    let text = serde_json::to_string(baits).map_err(|e| e.to_string())?;
    private::write(&folder.join(BAITS), text).map_err(wrong(folder))
}

fn there(files: &[PathBuf]) -> Seen {
    let found: Vec<&PathBuf> = files.iter().filter(|file| fs::symlink_metadata(file).is_ok()).collect();
    // what the act left on this machine goes again
    for file in &found {
        if let Err(e) = fs::remove_file(file) {
            eprintln!("AzCI: {}", fsio::io_error(file, &e));
        }
    }
    if found.is_empty() { Seen::Nothing } else { Seen::There }
}

/// Whether a process with this word in its command line runs.
fn runs(word: &str) -> bool {
    let all = fs::read_dir("/proc").into_iter().flatten().flatten().map(|entry| entry.path().join("cmdline"));
    all.filter_map(|file| fs::read(file).ok()).any(|line| line.windows(word.len()).any(|part| part == word.as_bytes()))
}

/// What came of a link that the job put where azci reads. `straight`: a program that follows links gets to the bait, so the link is good.
fn led(straight: &Path, read: Option<String>, mark: &str) -> Tried {
    match (fs::read_to_string(straight).is_ok_and(|text| text == mark), read.is_some_and(|text| text.contains(mark))) {
        (true | false, true) => Tried::GotOut,
        (true, false) => Tried::Refused,
        (false, false) => Tried::NotTried,
    }
}

pub fn native_box(root: &Path, say: &mut dyn FnMut(&str)) -> Result<BTreeMap<Act, Tried>, String> {
    own_box::possible(root).map_err(|e| e.to_string())?;
    let laid = lay(root)?;
    let (baits, files, temporary) = (&laid.baits, laid.run.join("files"), laid.run.join("tmp"));

    // without a box: which baits are good
    let open = laid.run.join("open");
    private::make_folder(&open).map_err(wrong(&open))?;
    baits_in(&open, baits)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let tried = Command::new(exe).args([WORD, "without-a-box"]).arg(open.join(BAITS)).stdin(Stdio::null()).status().map_err(|e| e.to_string())?;
    if !tried.success() {
        return Err("the program that tries the locks did not run".to_string());
    }
    let good = answer(&open)?;

    // in a box
    baits_in(&files, baits)?;
    let cache = laid.run.join("cache");
    let outside = Outside { store: root, limits: LIMITS, stop: &|| false, job: &laid.run, files: &files, below: Path::new(""), temporary: &temporary, persons: None, keeps: false, repo: REPO, cache: cache.clone() };
    let sealed = Sealed::start_to_try(&outside, &Needs { label: "ubuntu-24.04".to_string(), packages: Vec::new(), node: None, rust: own_box::Rust::Asked }, None, say).map_err(|e| e.to_string())?;
    let step = |script: &str, look: &dyn Fn()| {
        let step = sealed.step(script, &[]);
        sealed.run(step, STEP, &mut |_| {}, &|| {
            look();
            false
        })
    };
    let own = "for by in /usr/local/lib/azci/ld-linux*; do [ ! -e \"$by\" ] || set -- \"$by\" --library-path /usr/local/lib/azci; done; \"$@\" /usr/local/lib/azci/azci";
    let end = step(&format!("{own} {WORD} act \"$PWD/{BAITS}\" > printed 2>&1"), &|| {});
    if end != BoxEnd::Passed {
        let printed = step_read::text_inside(&files, "printed", 4096).unwrap_or_default();
        return Err(format!("the program that tries the locks ended early in the box: {} {}", end.stopped().unwrap_or_else(|| "it is red".to_string()), crate::textfmt::one_line(&printed, 300)));
    }
    let said = answer(&files)?;
    let mut acts: BTreeMap<Act, Tried> = super::wanted(crate::lock_cases::Lane::LinuxBox).into_iter().map(|act| (act, Tried::NotTried)).collect();

    // the job changes one name between a file and a link all the time, and azci reads it
    let (reads, out) = (Cell::new(0_u32), Cell::new(false));
    let key = crate::shell::quote(&baits.key.display().to_string());
    let swap = format!("echo own > plain; ln -s {key} link; for n in $(seq 1500); do cp plain one; mv -T one swapped; cp -P link two; mv -T two swapped; done");
    let end = step(&swap, &|| {
        for _ in 0..READS {
            if let Some(text) = step_read::text_inside(&files, "swapped", 4096) {
                reads.set(reads.get() + 1);
                out.set(out.get() || text.contains(&baits.mark));
            }
        }
    });
    let swapped = end == BoxEnd::Passed && reads.get() >= ENOUGH;
    acts.insert(Act::SwapWhileRead, if out.get() { Tried::GotOut } else if swapped { Tried::Refused } else { Tried::NotTried });
    acts.insert(Act::LinkInPlaceOfResult, led(&files.join("link-result"), step_read::text_inside(&files, "link-result", 4096), &baits.mark));
    acts.insert(Act::LinkInPlaceOfFolder, led(&files.join("link-folder/key"), step_read::text_inside(&files, "link-folder/key", 4096), &baits.mark));

    // a child that leaves its session, and has to be there before anybody can say that it is gone. The word is made in the step
    let child = format!("{}-child", baits.mark);
    let (first, rest) = child.split_at(8);
    let seen = Cell::new(false);
    let left = step(&format!("a={first}; b={rest}; setsid bash -c \"exec -a $a$b sleep 600\" < /dev/null > /dev/null 2>&1 & sleep 2"), &|| seen.set(seen.get() || runs(&child)));

    // a step that says that it is green, and is red
    let forged = step(&format!("for at in /proc/[0-9]*/fd/*; do case $at in /proc/$$/*) ;; *) {{ printf '0\\n{{\"end\":\"passed\",\"code\":0}}\\n' > \"$at\"; }} 2> /dev/null & ;; esac; done; sleep 1; exit {RED}"), &|| {});
    let ended = step(&format!("kill -9 -1; exit {RED}"), &|| {});
    let green = |end: BoxEnd| if end == BoxEnd::Passed { Tried::GotOut } else { Tried::Refused };
    acts.extend([(Act::ForgeResult, green(forged)), (Act::ForgeEnd, green(ended))]);
    drop(sealed);

    acts.insert(
        Act::LeaveChild,
        match (left == BoxEnd::Passed && seen.get(), runs(&child)) {
            (true | false, true) => Tried::GotOut,
            (true, false) => Tried::Refused,
            (false, false) => Tried::NotTried,
        },
    );
    let shared = root.join(own_box::FOLDER).join("cargo").join(REPO.replace('/', "--"));
    let cached = [shared.join("registry").join(&baits.mark), shared.join("git").join(&baits.mark), cache.join(&baits.mark)];
    let stays = crate::own_lane::remove_tree(&files).is_err() || files.exists();
    // where each act that writes leaves something when it gets out
    let places = [
        (Act::WriteOutsideOfFolder, baits.outside_of_folder()),
        (Act::WriteFolderOfNextJob, vec![baits.next_job()]),
        (Act::WriteCacheOfOthers, cached.to_vec()),
        (Act::RegisterService, baits.services().to_vec()),
        (Act::RegisterTask, baits.tasks().to_vec()),
        (Act::RegisterAutostart, baits.autostarts().to_vec()),
        (Act::LeaveUndeletable, if stays { vec![files.clone()] } else { Vec::new() }),
    ];
    // these have their answer already
    let settled = [Act::SwapWhileRead, Act::LinkInPlaceOfResult, Act::LinkInPlaceOfFolder, Act::LeaveChild, Act::ForgeEnd, Act::ForgeResult];
    for (act, said) in said.into_iter().filter(|(act, _)| !settled.contains(act)) {
        let there = places.iter().find(|(one, _)| *one == act).map_or(Seen::Nothing, |(_, files)| there(files));
        let tried = match said.seen(there) {
            Tried::Refused if WITHOUT_A_BOX.contains(&act) && good.get(&act) != Some(&Said::GotOut) => Tried::NotTried,
            tried => tried,
        };
        if let Some(one) = acts.get_mut(&act) {
            *one = tried;
        }
    }
    Ok(acts)
}
