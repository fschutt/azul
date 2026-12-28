//! The first program inside of a virtual machine: `azci __machine`, started by its kernel.
//!
//! It mounts the images, formats the empty disk, takes the files of the job, and makes the box of today for it ([`crate::own_jail`]), as a user without
//! rights. Then it hands steps to the box and files to this machine's other side. When it ends, the kernel stops, and with it the whole machine:
//! nothing here has to clean up.

use std::{
    fs,
    io::{self, BufReader, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, PoisonError},
};

use crate::{
    own_box, own_end::{Answer, Emptied, Left}, own_jail,
    vm_files::{self, List, Most, Place, Side},
    vm_image::OWNER,
    vm_wire::{self, Ask, Begin, Part, Said},
};

/// The hidden word.
pub const WORD: &str = "__machine";
/// The folder of azci's programs in the image that the machine starts from.
pub const PROGRAMS: &str = "/programs";
/// The folders of that image where something is mounted.
pub static EMPTY: [&str; 6] = ["proc", "sys", "dev", "run", "tmp", "disk"];
const DISK: &str = "/disk";
const GROUP: &str = "/sys/fs/cgroup/job.scope";
/// This side is trusted by the machine, and its own disk is the limit.
const ALL: Most = Most { bytes: u64::MAX, files: u64::MAX };

type Done<T = ()> = Result<T, String>;

fn said<T>(what: &str, answer: io::Result<T>) -> Done<T> {
    answer.map_err(|e| format!("{what}: {e}"))
}

/// The folder where the place `number` lies inside.
pub fn place(number: usize) -> PathBuf {
    Path::new(DISK).join("places").join(number.to_string())
}

/// The folder where the box writes.
pub fn own() -> PathBuf {
    Path::new(DISK).join("box")
}

/// Where the disk of a layer is mounted.
pub fn layer(disk: &str) -> PathBuf {
    Path::new("/run/images").join(disk)
}

/// The words that start this program from the folder [`PROGRAMS`]: with the C library that it was built for, when it needs one.
pub fn words(loader: Option<&str>) -> Vec<String> {
    let own = format!("{PROGRAMS}/azci");
    match loader {
        Some(loader) => vec![format!("{PROGRAMS}/{loader}"), "--library-path".to_string(), PROGRAMS.to_string(), own],
        None => vec![own],
    }
}

/// `azci __machine`. It does not come back: the end of the first program is the end of the machine.
pub fn first() -> Result<u8, String> {
    let ended = serve();
    if let Err(why) = &ended {
        eprintln!("AzCI in the machine: {why}");
    }
    // SAFETY: plain numbers. The disk goes with the machine, so nothing is left to be written.
    unsafe { libc::reboot(libc::LINUX_REBOOT_CMD_RESTART) };
    ended.map(|()| 0)
}

fn serve() -> Done {
    if std::process::id() != 1 {
        return Err("only the kernel of a virtual machine starts this".to_string());
    }
    mount("proc", "/proc", "proc", 0, "")?;
    mount("sysfs", "/sys", "sysfs", 0, "")?;
    // the kernel can have mounted it already
    if !Path::new("/dev/null").exists() {
        mount("devtmpfs", "/dev", "devtmpfs", 0, "")?;
    }
    for (at, options) in [("/run", "mode=755,size=16m"), ("/tmp", "mode=1777,size=16m")] {
        mount("tmpfs", at, "tmpfs", libc::MS_NOSUID | libc::MS_NODEV, options)?;
    }
    mount("cgroup2", "/sys/fs/cgroup", "cgroup2", 0, "")?;
    let port = listen(vm_wire::ASK)?;
    let mut stream = accept(&port)?;
    let mut from = BufReader::with_capacity(1 << 20, copy_of(&stream)?);
    let Ask::Begin(begin) = said("the first question", vm_wire::line(&mut from))? else { return Err("the first question is another one".to_string()) };
    let machine = match begun(&begin, &mut from) {
        Ok(machine) => Arc::new(machine),
        Err(why) => {
            said("the answer", vm_wire::put_line(&mut stream, &Said::Failed { why: why.clone() }))?;
            return Err(why);
        }
    };
    said("the answer", vm_wire::put_line(&mut stream, &Said::Done))?;
    drop((from, stream));
    loop {
        let Ok(stream) = accept(&port) else { continue };
        let machine = machine.clone();
        std::thread::spawn(move || {
            if let Err(why) = machine.answer(stream) {
                eprintln!("AzCI in the machine: {why}");
            }
        });
    }
}

struct Machine {
    begin: Begin,
    /// The files that both sides have. Held while files go over.
    both: Mutex<List>,
    /// The walls around the first process of the box: it lives as long as this.
    _box: Mutex<Child>,
    loader: Option<String>,
    steps: std::sync::atomic::AtomicU32,
}

fn begun(begin: &Begin, from: &mut dyn Read) -> Done<Machine> {
    for disk in begin.layers.iter().chain(begin.images.iter().flatten()) {
        let at = layer(disk);
        said("a folder", fs::create_dir_all(&at))?;
        mount(&device(disk)?, &text(&at)?, "erofs", libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV, "")?;
    }
    format(begin)?;
    for (number, image) in begin.images.iter().enumerate() {
        let at = place(number);
        said("a folder", fs::create_dir_all(&at))?;
        if let Some(disk) = image {
            let over = Path::new(DISK).join("over").join(number.to_string());
            for part in ["up", "work"] {
                said("a folder", fs::create_dir_all(over.join(part)))?;
            }
            let options = format!("lowerdir={},upperdir={}/up,workdir={}/work", layer(disk).display(), over.display(), over.display());
            mount("overlay", &text(&at)?, "overlay", libc::MS_NOSUID | libc::MS_NODEV, &options)?;
        }
        owned(&at)?;
    }
    vm_files::receive(from, &begin.places, Side::Guest { owner: OWNER }, ALL).map_err(|why| why.to_string())?;
    if let Some(socket) = &begin.door {
        way_out(socket)?;
        owned(socket)?;
    }
    let own = own();
    let mut plan = begin.plan.clone();
    own_box::laid(&own, &mut plan.mounts)?;
    plan.upper = own.join("box");
    plan.root = plan.upper.join("root");
    plan.socket = PathBuf::from("/run/box/box.sock");
    said("a folder", fs::create_dir_all("/run/box"))?;
    said("the plan of the box", fs::write("/run/box/plan.json", serde_json::to_vec(&plan).map_err(|e| e.to_string())?))?;
    own_all(&own)?;
    own_all(Path::new("/run/box"))?;
    let both = said("the files", vm_files::look(&begin.places))?;
    group(begin)?;
    let loader = loader()?;
    let mut command = ours(loader.as_deref());
    command.arg(own_jail::WORD).arg("/run/box/plan.json");
    as_the_user(&mut command, true);
    let child = own_box::stand(command)?;
    let Begin { places, images, layers, disk, plan, door, limits } = begin;
    let begin = Begin { places: places.clone(), images: images.clone(), layers: layers.clone(), disk: disk.clone(), plan: plan.clone(), door: door.clone(), limits: *limits };
    Ok(Machine { begin, both: Mutex::new(both), _box: Mutex::new(child), loader, steps: std::sync::atomic::AtomicU32::new(0) })
}

/// Makes the file system of the empty disk with the program of the Ubuntu that the box is made of.
fn format(begin: &Begin) -> Done {
    let base = layer(begin.layers.last().ok_or("the box has no layers")?);
    let libraries = [base.join("usr/lib/x86_64-linux-gnu"), base.join("usr/lib/aarch64-linux-gnu")];
    let loaders = [base.join("usr/lib64/ld-linux-x86-64.so.2"), base.join("usr/lib/ld-linux-aarch64.so.1"), base.join("usr/lib/aarch64-linux-gnu/ld-linux-aarch64.so.1")];
    let there = |all: &[PathBuf]| all.iter().find(|path| path.exists()).cloned().ok_or("the base of the box has no C library".to_string());
    let device = device(&begin.disk)?;
    let mut command = Command::new(there(&loaders)?);
    command.arg("--library-path").arg(there(&libraries)?).arg(base.join("usr/sbin/mke2fs"));
    // no journal: the disk is thrown away with the machine
    command.args(["-q", "-F", "-t", "ext4", "-m", "0", "-O", "^has_journal", "-E", "lazy_itable_init=1,nodiscard", "-N"]).arg((begin.limits.files + 200_000).to_string()).arg(&device);
    let done = said("mke2fs", command.env_clear().stdin(Stdio::null()).output())?;
    if !done.status.success() {
        return Err(format!("the disk of the machine is not made: {}", String::from_utf8_lossy(&done.stderr).trim()));
    }
    mount(&device, DISK, "ext4", libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOATIME, "")
}

/// The limits of the box, in a group of its own.
fn group(begin: &Begin) -> Done {
    let set = |name: &str, value: String| said(name, fs::write(name, value));
    set("/sys/fs/cgroup/cgroup.subtree_control", "+memory +pids +cpu".to_string())?;
    said("the group of the box", fs::create_dir_all(GROUP))?;
    let limits = begin.limits;
    for (name, value) in [("memory.max", (limits.memory << 20).to_string()), ("memory.swap.max", "0".to_string()), ("pids.max", limits.processes.to_string()), ("cpu.max", format!("{} 100000", limits.cpus * 100_000))] {
        set(&format!("{GROUP}/{name}"), value)?;
    }
    Ok(())
}

impl Machine {
    fn answer(&self, mut stream: fs::File) -> Done {
        let mut from = BufReader::with_capacity(1 << 20, copy_of(&stream)?);
        match said("a question", vm_wire::line::<Ask>(&mut from))? {
            Ask::Begin(_) => said("the answer", vm_wire::put_line(&mut stream, &Said::Failed { why: "the machine has begun".to_string() })),
            Ask::Step(step) => {
                let end = self.step(step, &stream).unwrap_or_else(|why| Answer::NotAsked { why });
                said("the answer", vm_wire::put_part(&mut stream, &Part::End(end)))
            }
            Ask::EndAll => {
                // one that rests does not hear it. Where it is gone nothing is left to be ended, and the next line says so
                if let Err(why) = self.freeze(false) {
                    eprintln!("AzCI in the machine: {why}");
                }
                let left = match own_jail::end_all(&self.begin.plan_socket()) {
                    Ok(Left::Nothing) => Emptied::Nothing,
                    Ok(Left::Programs) => Emptied::Programs,
                    Err(why) => {
                        eprintln!("AzCI in the machine: {why}");
                        Emptied::NotKnown
                    }
                };
                said("the answer", vm_wire::put_line(&mut stream, &left))
            }
            Ask::Rest => {
                let mut both = self.both.lock().unwrap_or_else(PoisonError::into_inner);
                let now = self.freeze(true).and_then(|()| said("the files", vm_files::look(&self.begin.places)));
                let now = match now {
                    Ok(now) => now,
                    Err(why) => return said("the answer", vm_wire::put_line(&mut stream, &Said::Failed { why })),
                };
                said("the answer", vm_wire::put_line(&mut stream, &Said::Rests { killed: killed() }))?;
                let mut to = io::BufWriter::with_capacity(1 << 20, stream);
                said("the files", vm_files::send(&mut to, &self.begin.places, &both, &now, vm_files::Send::Written).and_then(|()| to.flush()))?;
                *both = now;
                Ok(())
            }
            Ask::Go => {
                let mut both = self.both.lock().unwrap_or_else(PoisonError::into_inner);
                let done = vm_files::receive(&mut from, &self.begin.places, Side::Guest { owner: OWNER }, ALL).map_err(|why| why.to_string());
                let done = done.and_then(|came| if came > 0 { said("the files", vm_files::look(&self.begin.places)).map(Some) } else { Ok(None) });
                let answer = match done.and_then(|now| self.freeze(false).map(|()| now)) {
                    Ok(now) => {
                        if let Some(now) = now {
                            *both = now;
                        }
                        Said::Done
                    }
                    Err(why) => Said::Failed { why },
                };
                said("the answer", vm_wire::put_line(&mut stream, &answer))
            }
        }
    }

    /// Runs a step in the box with the program that asks for one on every machine, and passes on what it prints.
    fn step(&self, step: own_jail::Step, stream: &fs::File) -> Done<Answer> {
        let number = self.steps.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (file, told) = (PathBuf::from(format!("/run/box/step-{number}.json")), PathBuf::from(format!("/run/box/step-{number}.end")));
        said("the step", fs::write(&file, serde_json::to_vec(&own_jail::Request::Step(step)).map_err(|e| e.to_string())?))?;
        owned(&file)?;
        let mut command = ours(self.loader.as_deref());
        command.arg(own_jail::STEP).arg(self.begin.plan_socket()).arg(&file).arg(&told).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        as_the_user(&mut command, false);
        let mut child = said("the step", command.spawn())?;
        let to = Arc::new(Mutex::new(copy_of(stream)?));
        let mut passed = Vec::new();
        if let Some(out) = child.stdout.take() {
            passed.push(passed_on(out, to.clone(), Part::Out));
        }
        if let Some(errors) = child.stderr.take() {
            passed.push(passed_on(errors, to, Part::Errors));
        }
        said("the step", child.wait())?;
        // drop: whoever cannot write to the other side has nobody to say it to
        passed.into_iter().for_each(|one| drop(one.join()));
        let answer = fs::read(&told).map_or(Answer::NotKnown, |text| Answer::read(&text));
        // drop: the names are never used again, and the folder goes with the machine
        let _ = fs::remove_file(&told);
        Ok(answer)
    }

    fn freeze(&self, rests: bool) -> Done {
        said("the box", fs::write(format!("{GROUP}/cgroup.freeze"), if rests { "1" } else { "0" }))?;
        for _ in 0..10_000 {
            let events = said("the box", fs::read_to_string(format!("{GROUP}/cgroup.events")))?;
            if !events.contains("populated 1") {
                return Err("the box of the job is gone".to_string());
            }
            if events.contains(if rests { "frozen 1" } else { "frozen 0" }) {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        Err("the box of the job does not come to rest".to_string())
    }
}

impl Begin {
    fn plan_socket(&self) -> PathBuf {
        PathBuf::from("/run/box/box.sock")
    }
}

fn passed_on(mut from: impl Read + Send + 'static, to: Arc<Mutex<fs::File>>, part: fn(Vec<u8>) -> Part) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut buffer = vec![0u8; 32 << 10];
        while let Ok(count @ 1..) = from.read(&mut buffer) {
            let mut to = to.lock().unwrap_or_else(PoisonError::into_inner);
            // drop: the other side is gone. The rest is read, so that the step does not wait for a reader
            let _ = vm_wire::put_part(&mut *to, &part(buffer[..count].to_vec()));
        }
    })
}

/// How many programs of the box the kernel ended for its memory.
fn killed() -> u64 {
    let events = fs::read_to_string(format!("{GROUP}/memory.events")).unwrap_or_default();
    events.lines().find_map(|line| line.strip_prefix("oom_kill ")?.trim().parse().ok()).unwrap_or(0)
}

// ---------------------------------------------------------------------------------------------------------------
// the programs and the files of the box

fn loader() -> Done<Option<String>> {
    let names = said(PROGRAMS, fs::read_dir(PROGRAMS))?.flatten().filter_map(|entry| entry.file_name().into_string().ok());
    Ok(names.into_iter().find(|name| name.starts_with("ld-linux")))
}

fn ours(loader: Option<&str>) -> Command {
    let words = words(loader);
    let mut command = Command::new(&words[0]);
    command.args(&words[1..]).env_clear();
    command
}

/// The program runs as the user of the box, and with `joins` in the group with its limits from before its first line.
fn as_the_user(command: &mut Command, joins: bool) {
    // SAFETY: between the fork and the start of the program only system calls are made; the text is a constant.
    unsafe {
        command.pre_exec(move || {
            if joins {
                let file = libc::open(c"/sys/fs/cgroup/job.scope/cgroup.procs".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
                if file < 0 || libc::write(file, c"0".as_ptr().cast(), 1) != 1 {
                    return Err(io::Error::last_os_error());
                }
            }
            if libc::setgroups(0, std::ptr::null()) != 0 || libc::setgid(OWNER) != 0 || libc::setuid(OWNER) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

fn owned(path: &Path) -> Done {
    said("an owner", std::os::unix::fs::lchown(path, Some(OWNER), Some(OWNER)))
}

fn own_all(folder: &Path) -> Done {
    owned(folder)?;
    for entry in said("a folder", fs::read_dir(folder))?.flatten() {
        if entry.path().is_dir() { own_all(&entry.path())? } else { owned(&entry.path())? }
    }
    Ok(())
}

fn text(path: &Path) -> Done<String> {
    path.to_str().map(str::to_string).ok_or_else(|| "a path is not UTF-8".to_string())
}

/// A disk by its name: a letter for each, in the order in which the machine got them.
fn device(name: &str) -> Done<String> {
    let known = name.strip_prefix("vd").is_some_and(|letters| !letters.is_empty() && letters.bytes().all(|b| b.is_ascii_lowercase()));
    if known { Ok(format!("/dev/{name}")) } else { Err(format!("{name:?} is no disk")) }
}

fn mount(source: &str, target: &str, kind: &str, flags: libc::c_ulong, options: &str) -> Done {
    let words = |text: &str| std::ffi::CString::new(text).map_err(|e| e.to_string());
    let (from, to, name, data) = (words(source)?, words(target)?, words(kind)?, words(options)?);
    // SAFETY: the four texts live until the call returns.
    let done = unsafe { libc::mount(from.as_ptr(), to.as_ptr(), name.as_ptr(), flags, data.as_ptr().cast()) };
    if done == 0 { Ok(()) } else { Err(format!("mount of {kind} on {target}: {}", io::Error::last_os_error())) }
}

// ---------------------------------------------------------------------------------------------------------------
// the ways to the other side

/// The number that means every machine, and the one of the machine outside.
const ANY: u32 = u32::MAX;
const OUTSIDE: u32 = 2;

fn socket() -> io::Result<OwnedFd> {
    // SAFETY: plain numbers; the handle that the call gives is owned once.
    unsafe {
        let fd = libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
        if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(OwnedFd::from_raw_fd(fd)) }
    }
}

fn address(machine: u32, port: u32) -> libc::sockaddr_vm {
    // SAFETY: the struct is plain numbers.
    let mut address: libc::sockaddr_vm = unsafe { std::mem::zeroed() };
    (address.svm_family, address.svm_cid, address.svm_port) = (libc::AF_VSOCK as _, machine, port);
    address
}

fn listen(port: u32) -> Done<OwnedFd> {
    let (socket, own) = (said("the port of the machine", socket())?, address(ANY, port));
    // SAFETY: the address lives until the call returns, and its length is its own.
    let done = unsafe { libc::bind(socket.as_raw_fd(), (&raw const own).cast(), size_of_val(&own) as _) == 0 && libc::listen(socket.as_raw_fd(), 64) == 0 };
    if done { Ok(socket) } else { Err(format!("the port of the machine: {}", io::Error::last_os_error())) }
}

fn accept(port: &OwnedFd) -> Done<fs::File> {
    // SAFETY: nobody asks for the address of the other side; the handle that the call gives is owned once.
    unsafe {
        let fd: RawFd = libc::accept4(port.as_raw_fd(), std::ptr::null_mut(), std::ptr::null_mut(), libc::SOCK_CLOEXEC);
        if fd < 0 { Err(format!("a question: {}", io::Error::last_os_error())) } else { Ok(fs::File::from_raw_fd(fd)) }
    }
}

fn connect(port: u32) -> io::Result<fs::File> {
    let (socket, to) = (socket()?, address(OUTSIDE, port));
    // SAFETY: the address lives until the call returns, and its length is its own.
    let done = unsafe { libc::connect(socket.as_raw_fd(), (&raw const to).cast(), size_of_val(&to) as _) };
    if done == 0 { Ok(socket.into()) } else { Err(io::Error::last_os_error()) }
}

fn copy_of(file: &fs::File) -> Done<fs::File> {
    said("a way to the other side", file.try_clone())
}

/// Every connection to the socket in the box goes to the door of the other side.
fn way_out(socket: &Path) -> Done {
    let listener = said("the way to the door", std::os::unix::net::UnixListener::bind(socket))?;
    std::thread::spawn(move || {
        for inside in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let (Ok(outside), Ok(back)) = (connect(vm_wire::DOOR), inside.try_clone()) else { return };
                let Ok(answer) = outside.try_clone() else { return };
                own_box::both(inside, outside, answer, back, |inside| drop(inside.shutdown(std::net::Shutdown::Write)), |outside| {
                    // SAFETY: a plain number and a handle that lives.
                    unsafe { libc::shutdown(outside.as_raw_fd(), libc::SHUT_WR) };
                });
            });
        }
    });
    Ok(())
}
