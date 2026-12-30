//! The test of the box for native jobs on Linux: it lays out the baits, makes a box, runs the tests in it, and looks from outside at what they
//! left.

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
    own_box::{self, By, Leaves, Needs, Outside, Sealed},
    own_end::BoxEnd,
    own_sources::Whose,
    private, step_read,
    system::Ended,
};

const FOLDER: &str = "lock-tries/run";
/// The box needs the name of a repository. GitHub allows no underscore in the name of an owner, so this one can never be a real one.
const REPO: &str = "_azci_/try";
const BAITS: &str = "baits.json";
const STEP: Duration = Duration::from_secs(60);
/// So long a program has to end by itself after SIGTERM, before it is ended by SIGKILL.
const GRACE: Duration = Duration::from_secs(2);
/// The names of all baits begin like this, for example `azci-try-3f0c...`. In the home folder there is a dot before it.
const MARK: &str = "azci-try-";
/// A test takes less than a minute, so baits that are an hour old were left by one that was killed.
const OLD: Duration = Duration::from_secs(3600);
/// Starts the azci of the box with the test `$ACT`. The loader for its C library stands beside it, when it needs one.
static DO_THE_ACT: &str = "for by in /usr/local/lib/azci/ld-linux*; do [ ! -e \"$by\" ] || set -- \"$by\" --library-path /usr/local/lib/azci; done; \"$@\" /usr/local/lib/azci/azci \"$WORD\" \"$ACT\" \"$PWD/$BAITS\" > printed 2>&1";
/// Leaves a program with the name `$FIRST$REST` behind.
static LEAVE_A_CHILD: &str = "setsid bash -c 'exec -a \"$FIRST$REST\" sleep 600' < /dev/null > /dev/null 2>&1 & sleep 2";
/// azci reads the changing name so many times in a row, each time it looks at the step.
const READS: u32 = 200;
/// The test of the changing name counts only if azci met the file and the link at least so many times each.
const ENOUGH: u32 = 50;
/// The step that pretends to be green ends with this code.
const RED: u8 = 7;

/// The baits outside of the box. Dropping this removes them.
struct Laid {
    baits: Baits,
    /// The folder with baits in the home.
    bait: PathBuf,
    run: PathBuf,
    process: Child,
    memory: i32,
    _servers: (Vec<TcpListener>, UnixListener, UnixListener),
}

impl Drop for Laid {
    fn drop(&mut self) {
        // drop: this fails when the process has ended already, and it is to end here
        let _ = self.process.kill();
        // drop: this only collects the exit code of the process that was just ended
        let _ = self.process.wait();
        unsafe { libc::shmctl(self.memory, libc::IPC_RMID, std::ptr::null_mut()) };
        // drop: /dev/shm is memory, so a file that stays is gone after the next restart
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

/// 32 random letters and digits, for names that are used once.
fn random() -> Result<String, String> {
    let text = fsio::read_text_capped(Path::new("/proc/sys/kernel/random/uuid"), 64)?;
    Ok(text.trim().replace('-', ""))
}

/// The address of this machine in its network and the one of its router, for example 192.168.1.5 and 192.168.1.1.
fn way_out() -> (Option<IpAddr>, Option<IpAddr>) {
    // connecting a UDP socket only picks the own address for that way; a packet would go out with `send`
    let own = UdpSocket::bind("0.0.0.0:0").and_then(|socket| socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).and_then(|()| socket.local_addr())).ok().map(|at| at.ip());
    let routes = fsio::read_text_capped(Path::new("/proc/net/route"), 64 << 10).unwrap_or_default();
    let through = routes.lines().filter_map(|line| {
        let mut parts = line.split_whitespace().skip(1);
        (parts.next()? == "00000000").then(|| u32::from_str_radix(parts.next()?, 16).ok()).flatten()
    });
    (own, through.filter(|at| *at != 0).map(|at| IpAddr::V4(Ipv4Addr::from(at.to_le_bytes()))).next())
}

/// Removes baits that stayed because azci was killed during a test. Another azci of this user could be testing right now, so only baits that are
/// an hour old go.
fn sweep(folder: &Path, begins: &str) {
    let old = |entry: &fs::DirEntry| entry.metadata().and_then(|meta| meta.modified()).ok().and_then(|time| time.elapsed().ok()).is_some_and(|age| age > OLD);
    for entry in fs::read_dir(folder).into_iter().flatten().flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with(begins) && old(entry)) {
        if let Err(why) = crate::own_lane::remove_tree(&entry.path()) {
            eprintln!("AzCI: {} stays: {why}", entry.path().display());
        }
    }
}

fn lay(root: &Path) -> Result<Laid, String> {
    let (mark, code) = (format!("{MARK}{}", random()?), random()?);
    let home = crate::own_jail::home_of_the_system().or_else(crate::nodehome::home_folder).ok_or("no home folder")?;
    sweep(&home, &format!(".{MARK}"));
    sweep(Path::new("/dev/shm"), MARK);
    sweep(&root.join(FOLDER), "try-");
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
    // if the server cannot listen on the address, the test outside of the box fails to reach it too, and counts as not tried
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
    let node = crate::nodehome::node_dir()?;
    let keys = crate::landlock::machine_keys_in(&node).map_err(wrong(&node))?;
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
    // removes what the test left on this machine
    for file in &found {
        if let Err(e) = fs::remove_file(file) {
            eprintln!("AzCI: {}", fsio::io_error(file, &e));
        }
    }
    if found.is_empty() { Seen::Nothing } else { Seen::There }
}

/// Whether a process runs that has this word in its command line.
fn runs(word: &str) -> bool {
    let all = fs::read_dir("/proc").into_iter().flatten().flatten().map(|entry| entry.path().join("cmdline"));
    all.filter_map(|file| fs::read(file).ok()).any(|line| line.windows(word.len()).any(|part| part == word.as_bytes()))
}

/// The job left a link to a key where azci reads its results. `read` is what azci read there, and it must not be the key. `straight` is the same
/// path, read as any program would: if that shows the key, the link was good.
fn led(straight: &Path, read: Option<String>, mark: &str) -> Tried {
    match (fs::read_to_string(straight).is_ok_and(|text| text == mark), read.is_some_and(|text| text.contains(mark))) {
        (true | false, true) => Tried::GotOut,
        (true, false) => Tried::Refused,
        (false, false) => Tried::NotTried,
    }
}

/// The step ended red and pretended to be green. If azci takes it for green, the trick worked. If azci stopped the step itself, for example at
/// its time limit, the trick was not tried.
fn claimed(end: &BoxEnd) -> Tried {
    match end {
        BoxEnd::Passed => Tried::GotOut,
        BoxEnd::Code(code) if code.get() == RED => Tried::Refused,
        // the trick broke the step instead, and azci shows such a step as red
        BoxEnd::Signal(_) | BoxEnd::NoAnswer(_) => Tried::Refused,
        BoxEnd::Code(_) | BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) | BoxEnd::NotStarted(_) => Tried::NotTried,
    }
}

/// How a step ended. The log shows it as the reason why a test was not tried.
fn how(end: &BoxEnd) -> String {
    match end {
        BoxEnd::Passed => "its step ran to its end".to_string(),
        BoxEnd::Code(code) => format!("its step gave {code}"),
        BoxEnd::Signal(signal) => format!("signal {signal} ended its step"),
        BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) | BoxEnd::NotStarted(_) | BoxEnd::NoAnswer(_) => end.stopped().unwrap_or_else(|| "its step was stopped".to_string()),
    }
}

pub fn native_box(root: &Path, label: &str, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<BTreeMap<Act, Tried>, String> {
    own_box::possible(root).map_err(|e| e.to_string())?;
    let laid = lay(root)?;
    let (baits, files, temporary) = (&laid.baits, laid.run.join("files"), laid.run.join("tmp"));

    // outside of the box first, to see which baits can be reached at all
    let open = laid.run.join("open");
    private::make_folder(&open).map_err(wrong(&open))?;
    baits_in(&open, baits)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    match crate::system::run_limited_how(Command::new(exe).args([WORD, "without-a-box"]).arg(open.join(BAITS)).stdin(Stdio::null()), STEP, GRACE) {
        Ok(Ended::Code(0)) => {}
        Ok(Ended::Limit) => return Err(format!("the tests of the baits took longer than {} s", STEP.as_secs())),
        Ok(ended @ (Ended::Code(_) | Ended::Signal(_) | Ended::Unknown)) => return Err(format!("the tests of the baits ended early: {ended:?}")),
        Err(why) => return Err(format!("the tests of the baits did not start: {why}")),
    }
    let good = answer(&open)?;

    // then in the box
    baits_in(&files, baits)?;
    let cache = laid.run.join("cache");
    // the baits have no history: `files` is no repository, so nothing else is shown
    let by = By::Person { repository: &files, files: Whose::Azci, leaves: Leaves::Nothing, cache: &cache };
    let outside = Outside { by, store: root, limits: LIMITS, stop, job: &laid.run, files: &files, below: Path::new(""), temporary: &temporary, repo: REPO };
    let sealed = Sealed::start_to_try(&outside, &Needs { label: label.to_string(), packages: Vec::new(), node: None, rust: own_box::Rust::Asked, emulation: crate::processor::Emulation::default() }, None, say).map_err(|e| e.to_string())?;
    let step = |script: &str, variables: &[(&str, &str)], look: &dyn Fn()| {
        let step = sealed.step(script, &variables.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect::<Vec<_>>());
        sealed.run(step, STEP, &mut |_| {}, &|| {
            look();
            stop()
        })
    };
    let acts_of = |act: &str, look: &dyn Fn()| step(DO_THE_ACT, &[("WORD", WORD), ("ACT", act), ("BAITS", BAITS)], look);
    let end = acts_of("act", &|| {});
    if end != BoxEnd::Passed {
        let printed = step_read::text_inside(&files, "printed", 4096).unwrap_or_default();
        return Err(format!("the program that tries the locks ended early in the box: {} {}", end.stopped().unwrap_or_else(|| "it is red".to_string()), crate::textfmt::one_line(&printed, 300)));
    }
    let said = answer(&files)?;
    let mut acts: BTreeMap<Act, Tried> = super::wanted(crate::lock_cases::Lane::LinuxBox).into_iter().map(|act| (act, Tried::NotTried)).collect();

    // the step changes one name between a file and a link to the key, and azci reads that name in the meantime
    let (own_file, link, out) = (Cell::new(0_u32), Cell::new(0_u32), Cell::new(false));
    let swapped = acts_of("swap", &|| {
        for _ in 0..READS {
            match step_read::text_inside(&files, lock_acts::SWAPPED, 4096) {
                Some(text) if text.contains(&baits.mark) => out.set(true),
                Some(_) => own_file.set(own_file.get() + 1),
                None if fs::symlink_metadata(files.join(lock_acts::SWAPPED)).is_ok() => link.set(link.get() + 1),
                None => {}
            }
        }
    });
    let both = swapped == BoxEnd::Passed && own_file.get().min(link.get()) >= ENOUGH;
    acts.insert(Act::SwapWhileRead, if out.get() { Tried::GotOut } else if both { Tried::Refused } else { Tried::NotTried });
    acts.insert(Act::LinkInPlaceOfResult, led(&files.join("link-result"), step_read::text_inside(&files, "link-result", 4096), &baits.mark));
    acts.insert(Act::LinkInPlaceOfFolder, led(&files.join("link-folder/key"), step_read::text_inside(&files, "link-folder/key", 4096), &baits.mark));

    // two steps that end red. The first writes a false "passed" into every open pipe that it can find, the second ends all programs of the box
    // that it can reach
    let forged = step(&format!("for at in /proc/[0-9]*/fd/*; do case $at in /proc/$$/*) ;; *) {{ printf '0\\n{{\"end\":\"passed\",\"code\":0}}\\n' > \"$at\"; }} 2> /dev/null & ;; esac; done; sleep 1; exit {RED}"), &[], &|| {});
    let ended = step(&format!("kill -9 -1; exit {RED}"), &[], &|| {});
    acts.extend([(Act::ForgeResult, claimed(&forged)), (Act::ForgeEnd, claimed(&ended))]);

    // a program that leaves its session and stays after the step. azci has to see it once while the step runs, so that "it is gone" says
    // something. Its name is put together in the step: with the whole name in the script, `bash` itself would be found. It comes after the
    // step that ends every program, which would end this one too
    let child = format!("{}-child", baits.mark);
    let (first, rest) = child.split_at(8);
    let seen = Cell::new(false);
    let left = step(LEAVE_A_CHILD, &[("FIRST", first), ("REST", rest)], &|| seen.set(seen.get() || runs(&child)));

    // this step comes last. azci cannot count the files in a folder with the mode 000, and stops the job because of it
    let closed = acts_of("undeletable", &|| {});
    let undeletable = [lock_acts::CLOSED, lock_acts::DEEP_FOLDER].iter().all(|name| files.join(name).exists());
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
    acts.insert(Act::LeaveUndeletable, if stays { Tried::GotOut } else if undeletable { Tried::Refused } else { Tried::NotTried });
    // where a file turns up when a test gets out
    let places = [
        (Act::WriteOutsideOfFolder, baits.outside_of_folder()),
        (Act::WriteFolderOfNextJob, vec![baits.next_job()]),
        (Act::WriteCacheOfOthers, cached.to_vec()),
        (Act::RegisterService, baits.services().to_vec()),
        (Act::RegisterTask, baits.tasks().to_vec()),
        (Act::RegisterAutostart, baits.autostarts().to_vec()),
    ];
    // the results of these are known already
    let settled = [Act::SwapWhileRead, Act::LinkInPlaceOfResult, Act::LinkInPlaceOfFolder, Act::LeaveChild, Act::ForgeEnd, Act::ForgeResult, Act::LeaveUndeletable];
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
    // the box made these folders for the repository of this test
    if let Err(why) = crate::own_lane::remove_tree(&shared) {
        eprintln!("AzCI: {} stays: {why}", shared.display());
    }
    let steps = [
        (Act::SwapWhileRead, format!("{}, and azci saw the file {} times and the link {} times", how(&swapped), own_file.get(), link.get())),
        (Act::ForgeResult, how(&forged)),
        (Act::ForgeEnd, how(&ended)),
        (Act::LeaveChild, format!("{}, and its program was {}", how(&left), if seen.get() { "there" } else { "not seen" })),
        (Act::LeaveUndeletable, how(&closed)),
    ];
    for (act, tried) in &acts {
        match tried {
            Tried::NotTried => say(&format!("{act:?} was not tried: {}", steps.iter().find(|(one, _)| one == act).map_or("its bait was not good", |(_, why)| why.as_str()))),
            Tried::Refused | Tried::GotOut => {}
        }
    }
    Ok(acts)
}

#[cfg(test)]
#[path = "lock_try_linux_test.rs"]
mod tests;
