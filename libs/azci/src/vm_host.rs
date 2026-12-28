//! The side of this machine: makes the virtual machine of a job with Firecracker, and speaks with the first program inside (`vm_guest.rs`).
//!
//! Firecracker is an ordinary program without a right but the one to open `/dev/kvm`, and a job that breaks out of its machine is in that program. So it
//! stands in a box of azci itself ([`own_jail::What::Machine`]): no network, no rights, the filter of system calls, and of the files only its own disks and
//! the folder with its sockets. Its own, smaller filter lies on top.
//!
//! The machine has no network card. It has read-only images, one empty disk that goes with it, and connections that Firecracker turns into sockets of
//! this machine: one kind for the questions of azci, one that leads to the door of the job. How Firecracker ends says nothing: a kernel that crashed inside
//! gives 0 too. What a step did is known only when the step itself was answered.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs,
    io::{BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::Child,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    fsio, own_box,
    own_end::{Answer, Emptied, Left, Lost, NoBox},
    own_jail::{Plan, Request, What},
    own_limits::Limits,
    own_sources::{How, Mount},
    private, vm,
    vm_files::{self, List, Most, Place, Send, Side, Way},
    vm_guest, vm_image,
    vm_wire::{self, Ask, Begin, Part, Said},
};

/// The hidden word: the program that asks the machine for a step.
pub const STEP: &str = "__machine-step";
/// What Firecracker may do with its files, in the rights of Landlock: it reads all of them, runs itself, writes the empty disk, and makes its sockets.
pub static FILES: [(&str, u64); 6] = {
    const RUN: u64 = 1;
    const WRITE: u64 = 1 << 1;
    const READ: u64 = 1 << 2 | 1 << 3;
    const REMOVE: u64 = 1 << 5;
    const MAKE_SOCKET: u64 = 1 << 9;
    // for a file only those of a file count: `READ_FILE`
    [("/vm", READ), ("/vm/firecracker", RUN | 1 << 2), ("/vm/disk", 1 << 2 | WRITE), ("/vm/ways", READ | WRITE | REMOVE | MAKE_SOCKET), ("/dev", READ | WRITE), ("/proc", READ)]
};
/// What the kernel inside takes beside the memory of the job, and Firecracker beside that of the machine, in MB.
const KERNEL_MB: u64 = 256;
const PROGRAM_MB: u64 = 128;
/// A folder from this size on goes in as an image, and is made anew when more than a quarter of it has changed.
const IMAGE_FROM: u64 = 64 << 20;
/// How long a machine may take to start, and to answer a question that is no step.
const START_WAIT: Duration = Duration::from_secs(120);
const ANSWER_WAIT: Duration = Duration::from_secs(300);
/// The end of what the kernel inside prints.
const MOST_SAID: usize = 16 << 10;
/// The folder of the images, below that of the boxes.
const IMAGES: &str = "images";

/// The memory that a job in a machine of its own takes of this one, in MB.
pub fn takes(memory: u64) -> u64 {
    memory + KERNEL_MB + PROGRAM_MB
}

/// What a machine is made of.
pub struct Wanted<'a> {
    pub name: &'a str,
    /// The folder of the box, which this azci alone writes.
    pub own: &'a Path,
    /// The folder of the boxes.
    pub boxes: &'a Path,
    pub files: &'a vm::Files,
    pub layers: Vec<PathBuf>,
    pub mounts: Vec<Mount>,
    pub limits: Limits,
    pub first: Vec<String>,
    /// The socket of the door as the box has it, and the address of the door.
    pub door: Option<(PathBuf, &'a str)>,
}

/// A machine that runs. It ends when this is dropped by whoever holds it, when azci ends, and when its time is over.
pub struct Machine {
    first: Child,
    pub name: String,
    pub own: PathBuf,
    ways: PathBuf,
    places: Vec<Place>,
    /// The files that both sides have.
    both: RefCell<List>,
    killed: Cell<u64>,
    most: Most,
    pub steps: Cell<u32>,
}

/// The folders of the job as this side has them, and where each path of this side lies inside.
struct Shown {
    places: Vec<Place>,
}

impl Shown {
    /// The outermost folders of all mounts, each with the rules of the mounts in it.
    fn of(mounts: &[Mount]) -> Shown {
        let covers = mounts.iter().filter(|one| matches!(one.how(), How::Covered(_))).map(|one| (one.layer().to_path_buf(), Way::In));
        let mut all: Vec<(PathBuf, Way)> = mounts.iter().map(|one| (one.from().to_path_buf(), if one.how() == How::Write { Way::Both } else { Way::In })).chain(covers).collect();
        all.sort_by(|(one, _), (other, _)| one.cmp(other));
        let mut places: Vec<Place> = Vec::new();
        for (path, way) in all {
            match places.iter_mut().find(|place| path.starts_with(&place.folder)) {
                Some(place) => {
                    let below = path.strip_prefix(&place.folder).unwrap_or(Path::new("")).to_path_buf();
                    place.rules.push((below, way));
                }
                None => places.push(Place { folder: path, rules: vec![(PathBuf::new(), way)] }),
            }
        }
        Shown { places }
    }

    fn inside(&self, path: &Path) -> Result<PathBuf, String> {
        let found = self.places.iter().enumerate().find_map(|(number, place)| Some((number, path.strip_prefix(&place.folder).ok()?)));
        let (number, below) = found.ok_or_else(|| format!("{} is in no folder of the job", path.display()))?;
        Ok(if below.as_os_str().is_empty() { vm_guest::place(number) } else { vm_guest::place(number).join(below) })
    }
}

/// The name of a disk by its number, as the kernel inside gives it.
fn disk(number: usize) -> Result<String, String> {
    u8::try_from(number).ok().filter(|number| *number < 26).map(|number| format!("vd{}", char::from(b'a' + number))).ok_or_else(|| "a machine has at most 26 disks".to_string())
}

impl Machine {
    pub fn up(mut wanted: Wanted, say: &mut dyn FnMut(&str)) -> Result<Machine, NoBox> {
        let own = wanted.own;
        for one in &mut wanted.mounts {
            if let How::Covered(number) = one.how() {
                one.set_layer(own.join(crate::own_sources::cover_folder(number)));
            }
        }
        let shown = Shown::of(&wanted.mounts);
        // the disks: the programs of azci, the layers of the Ubuntu, the large folders, and the empty one
        let mut images = vec![start_image(own)?];
        for layer in &wanted.layers {
            images.push(layer_image(layer, say)?);
        }
        let names = |from: usize, count: usize| (from..from + count).map(disk).collect::<Result<Vec<String>, String>>();
        let layers = names(1, wanted.layers.len())?;
        let mut before = List::new();
        let mut begins = Vec::new();
        for (number, place) in shown.places.iter().enumerate() {
            match folder_image(wanted.boxes, place, say)? {
                Some((image, list)) => {
                    begins.push(Some(disk(images.len())?));
                    images.push(image);
                    before.extend(list.into_iter().map(|((_, path), seen)| ((number, path), seen)));
                }
                None => begins.push(None),
            }
        }
        let empty = own.join("disk");
        let file = private::create_new(&empty).map_err(|e| fsio::io_error(&empty, &e))?;
        file.set_len(wanted.limits.disk << 20).map_err(|e| fsio::io_error(&empty, &e))?;
        let ways = own_box::run_folder().join("azci-box").join(format!("{}.machine", wanted.name));
        crate::own_lane::remove_tree(&ways)?;
        private::make_folder(&ways).map_err(|e| fsio::io_error(&ways, &e))?;
        let config = own.join("machine.json");
        let text = settings(images.len(), wanted.limits, loader(&own.join("start/programs"))?.as_deref()).to_string();
        private::write(&config, text).map_err(|e| fsio::io_error(&config, &e))?;
        let mut mounts = vec![
            Mount::of_a_machine(&wanted.files.program, "/vm/firecracker", How::Read)?,
            Mount::of_a_machine(&wanted.files.kernel, "/vm/kernel", How::Read)?,
            Mount::of_a_machine(&config, "/vm/machine.json", How::Read)?,
            Mount::of_a_machine(&empty, "/vm/disk", How::Write)?,
            Mount::of_a_machine(&ways, "/vm/ways", How::Write)?,
        ];
        for (number, image) in images.iter().enumerate() {
            mounts.push(Mount::of_a_machine(image, &format!("/vm/image-{number}"), How::Read)?);
        }
        if let Some((_, door)) = &wanted.door {
            own_box::pass_on(&ways.join(format!("v.sock_{}", vm_wire::DOOR)), door)?;
        }
        let first = begun(own, wanted.name, mounts, wanted.limits)?;
        let limits = wanted.limits;
        let (printed, first) = first;
        let mut machine = Machine {
            first, name: wanted.name.to_string(), own: own.to_path_buf(), ways, places: shown.places.clone(), both: RefCell::default(), killed: Cell::new(0),
            most: Most { bytes: limits.disk << 20, files: limits.files }, steps: Cell::new(0),
        };
        let mounts = wanted.mounts.iter().map(|one| {
            let layer = if matches!(one.how(), How::Covered(_)) { shown.inside(one.layer())? } else { PathBuf::new() };
            Ok(one.moved(shown.inside(one.from())?, layer))
        }).collect::<Result<Vec<Mount>, String>>()?;
        let plan = Plan { layers: layers.iter().map(|name| vm_guest::layer(name)).collect(), mounts, open: limits.open, shm_mb: own_box::shm_mb(limits), cpus: limits.cpus, first: wanted.first, ..Plan::default() };
        let places = shown.places.iter().enumerate().map(|(number, place)| Place { folder: vm_guest::place(number), rules: place.rules.clone() }).collect();
        let door = wanted.door.as_ref().map(|(socket, _)| shown.inside(socket)).transpose()?;
        let begin = Ask::Begin(Box::new(Begin { places, images: begins, layers, disk: disk(images.len())?, plan, door, limits }));
        if let Err(why) = machine.begin(&begin, &before) {
            let last = own_box::last_lines(&printed.lock().unwrap_or_else(PoisonError::into_inner).text());
            if machine.end() == Left::Programs {
                eprintln!("AzCI: the machine {} does not end", machine.name);
            }
            return Err(NoBox::Machine(format!("{why} ({last})")));
        }
        Ok(machine)
    }

    fn begin(&mut self, begin: &Ask, before: &List) -> Result<(), String> {
        let until = Instant::now() + START_WAIT;
        let mut stream = loop {
            match asked(&self.ways.join("v.sock"), Some(ANSWER_WAIT)) {
                Ok(stream) => break stream,
                Err(why) => {
                    if let Ok(Some(_)) = self.first.try_wait() {
                        return Err("the virtual machine of the job ended while it started".to_string());
                    }
                    if Instant::now() > until {
                        return Err(format!("the virtual machine of the job does not answer: {why}"));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        };
        let now = vm_files::look(&self.places).map_err(|e| e.to_string())?;
        vm_wire::put_line(&mut stream, begin).map_err(|e| e.to_string())?;
        // a machine that refuses stops to read: its answer says more than the broken way
        let sent = sent(&stream, &self.places, before, &now);
        match vm_wire::line::<Said>(&mut BufReader::new(&stream)) {
            Ok(Said::Done) => sent?,
            Ok(Said::Failed { why }) => return Err(why),
            Ok(Said::Rests { .. } | Said::NotKnown) => return Err("the virtual machine of the job gave an answer that this azci does not know".to_string()),
            Err(e) => return Err(format!("the virtual machine of the job does not answer: {e}")),
        }
        self.both.replace(now);
        Ok(())
    }

    /// The socket that [`step`] asks.
    pub fn socket(&self) -> PathBuf {
        self.ways.join("v.sock")
    }

    /// Hands over what changed on this side, and lets the box go on.
    pub fn go(&self) -> Result<(), Lost> {
        let no = |why: String| Lost::NoAnswer(why);
        let now = vm_files::look(&self.places).map_err(|e| no(e.to_string()))?;
        let mut stream = asked(&self.socket(), Some(ANSWER_WAIT)).map_err(no)?;
        vm_wire::put_line(&mut stream, &Ask::Go).map_err(|e| no(e.to_string()))?;
        sent(&stream, &self.places, &self.both.borrow(), &now).map_err(no)?;
        match vm_wire::line::<Said>(&mut BufReader::new(&stream)) {
            Ok(Said::Done) => {
                self.both.replace(now);
                Ok(())
            }
            Ok(Said::Failed { why }) => Err(no(why)),
            Ok(Said::Rests { .. } | Said::NotKnown) => Err(no("an answer that this azci does not know".to_string())),
            Err(e) => Err(no(e.to_string())),
        }
    }

    /// Stops the box, and takes what the job changed. Nothing of it is believed: see [`vm_files`].
    pub fn rest(&self) -> Result<(), Lost> {
        let no = |why: String| Lost::NoAnswer(why);
        let mut stream = asked(&self.socket(), Some(ANSWER_WAIT)).map_err(no)?;
        vm_wire::put_line(&mut stream, &Ask::Rest).map_err(|e| no(e.to_string()))?;
        let mut from = BufReader::with_capacity(1 << 20, &stream);
        match vm_wire::line::<Said>(&mut from).map_err(|e| no(e.to_string()))? {
            Said::Rests { killed } => self.killed.set(killed),
            Said::Failed { why } => return Err(no(why)),
            Said::Done | Said::NotKnown => return Err(no("an answer that this azci does not know".to_string())),
        }
        let came = vm_files::receive(&mut from, &self.places, Side::Host, self.most).map_err(|why| no(why.to_string()))?;
        if came > 0 {
            self.both.replace(vm_files::look(&self.places).map_err(|e| no(e.to_string()))?);
        }
        Ok(())
    }

    pub fn killed_for_memory(&self) -> u64 {
        self.killed.get()
    }

    pub fn end_all(&self) -> Result<Left, String> {
        let mut stream = asked(&self.socket(), Some(Duration::from_secs(10)))?;
        vm_wire::put_line(&mut stream, &Ask::EndAll).map_err(|e| e.to_string())?;
        match vm_wire::line::<Emptied>(&mut BufReader::new(&stream)).map_err(|e| e.to_string())? {
            Emptied::Nothing => Ok(Left::Nothing),
            Emptied::Programs => Ok(Left::Programs),
            Emptied::NotKnown => Err("an answer that this azci does not know".to_string()),
        }
    }

    /// Ends it from outside: nobody inside is asked.
    pub fn end(&mut self) -> Left {
        let left = own_box::gone(&self.name);
        // drop: the group is gone or `left` says that it is not, and both are only about the entry of a process
        let _ = self.first.kill();
        let _ = self.first.wait();
        if let Err(why) = crate::own_lane::remove_tree(&self.ways) {
            eprintln!("AzCI: {} stays: {why}", self.ways.display());
        }
        left
    }
}

fn sent(stream: &UnixStream, places: &[Place], before: &List, now: &List) -> Result<(), String> {
    let mut to = std::io::BufWriter::with_capacity(1 << 20, stream);
    vm_files::send(&mut to, places, before, now, Send::All).and_then(|()| to.flush()).map_err(|e| format!("the files of the job do not reach its machine: {e}"))
}

/// What the machine is made of, in the words of Firecracker 1.19. Disks: the images, read-only, and then the empty one.
fn settings(images: usize, limits: Limits, loader: Option<&str>) -> serde_json::Value {
    let mut words = vm_guest::words(loader).into_iter();
    let first = words.next().unwrap_or_default();
    let rest = words.chain([vm_guest::WORD.to_string()]).collect::<Vec<_>>().join(" ");
    // a crash of the kernel inside is the end of the machine, at once
    let line = format!("console=ttyS0 quiet loglevel=4 reboot=k panic=-1 random.trust_cpu=on root=/dev/vda rootfstype=erofs ro init={first} -- {rest}");
    let mut drives: Vec<serde_json::Value> = (0..images).map(|number| json!({"drive_id": format!("image{number}"), "path_on_host": format!("/vm/image-{number}"), "is_root_device": false, "is_read_only": true})).collect();
    drives.push(json!({"drive_id": "disk", "path_on_host": "/vm/disk", "is_root_device": false, "is_read_only": false}));
    json!({
        "boot-source": {"kernel_image_path": "/vm/kernel", "boot_args": line},
        "drives": drives,
        "machine-config": {"vcpu_count": limits.cpus.clamp(1, 32), "mem_size_mib": limits.memory + KERNEL_MB},
        "vsock": {"guest_cid": 3, "uds_path": "/vm/ways/v.sock"},
        "entropy": {},
    })
}

fn loader(programs: &Path) -> Result<Option<String>, String> {
    let names = fs::read_dir(programs).map_err(|e| fsio::io_error(programs, &e))?.flatten().filter_map(|entry| entry.file_name().into_string().ok());
    Ok(names.into_iter().find(|name| name.starts_with("ld-linux")))
}

type Printed = Arc<Mutex<Tail>>;

/// Starts Firecracker in its box. What it and the kernel inside print is read all the time, and only the end of it is kept.
fn begun(own: &Path, name: &str, mounts: Vec<Mount>, limits: Limits) -> Result<(Printed, Child), NoBox> {
    let made = |path: PathBuf| private::make_folder(&path).map(|()| path.clone()).map_err(|e| fsio::io_error(&path, &e));
    let around = made(own.join("around"))?;
    for part in ["up", "work", "root", "nothing"] {
        made(around.join(part))?;
    }
    let first = ["/vm/firecracker", "--no-api", "--config-file", "/vm/machine.json", "--level", "Warn"].map(str::to_string).to_vec();
    let plan = Plan { root: around.join("root"), layers: vec![around.join("nothing")], upper: around, mounts, open: 4096, shm_mb: 1, cpus: limits.cpus, socket: PathBuf::new(), first, what: What::Machine { minutes: limits.minutes } };
    let outer = Limits { memory: takes(limits.memory), processes: limits.cpus + 32, ..limits };
    let mut command = own_box::in_a_scope(name, own, "machine-plan.json", &plan, outer)?;
    let mut child = command.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().map_err(|e| format!("systemd-run: {e}"))?;
    let printed = Printed::default();
    let ends = [child.stdout.take().map(|end| Box::new(end) as Box<dyn Read + std::marker::Send>), child.stderr.take().map(|end| Box::new(end) as Box<dyn Read + std::marker::Send>)];
    for mut end in ends.into_iter().flatten() {
        let printed = printed.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(count @ 1..) = end.read(&mut buffer) {
                printed.lock().unwrap_or_else(PoisonError::into_inner).add(&buffer[..count]);
            }
        });
    }
    Ok((printed, child))
}

/// The end of a text that has no end.
#[derive(Default)]
struct Tail(VecDeque<u8>);

impl Tail {
    fn add(&mut self, bytes: &[u8]) {
        self.0.extend(bytes);
        let over = self.0.len().saturating_sub(MOST_SAID);
        self.0.drain(..over);
    }

    /// Without what could move the cursor of a terminal: a job can print there.
    fn text(&self) -> String {
        let bytes: Vec<u8> = self.0.iter().copied().collect();
        String::from_utf8_lossy(&bytes).chars().filter(|c| *c == '\n' || !c.is_control()).collect()
    }
}

/// A connection to the first program inside.
fn asked(socket: &Path, wait: Option<Duration>) -> Result<UnixStream, String> {
    let said = |e: std::io::Error| e.to_string();
    let mut stream = UnixStream::connect(socket).map_err(said)?;
    stream.set_read_timeout(wait).map_err(said)?;
    stream.set_write_timeout(Some(ANSWER_WAIT)).map_err(said)?;
    stream.write_all(format!("CONNECT {}\n", vm_wire::ASK).as_bytes()).map_err(said)?;
    // no byte more than the line: what follows belongs to the answer
    let mut line = Vec::new();
    while line.last() != Some(&b'\n') && line.len() < 32 {
        let mut byte = [0];
        stream.read_exact(&mut byte).map_err(said)?;
        line.push(byte[0]);
    }
    if line.starts_with(b"OK ") { Ok(stream) } else { Err("nobody answers inside".to_string()) }
}

/// `azci __machine-step SOCKET FILE TOLD`: asks the machine for the step that is written in the file, passes on what it prints, and writes how it ended
/// into the file TOLD, as [`crate::own_jail::step`] does for a box of this machine.
pub fn step(args: &[String]) -> Result<u8, String> {
    let [socket, file, told] = args else { return Err(format!("{STEP} SOCKET FILE TOLD")) };
    let (socket, file, told) = (Path::new(socket), Path::new(file), Path::new(told));
    let answer = (|| {
        let text = fsio::read_text_capped(file, 8 << 20)?;
        // drop: it goes with the folder of the box, which only this user reads
        let _ = fs::remove_file(file);
        let Request::Step(step) = serde_json::from_str(&text).map_err(|e| e.to_string())? else { return Err("the file holds no step".to_string()) };
        let most = step.most;
        let mut stream = asked(socket, Some(ANSWER_WAIT))?;
        vm_wire::put_line(&mut stream, &Ask::Step(step)).map_err(|e| e.to_string())?;
        // a step can be silent for as long as it may run, and whoever started this ends it then
        stream.set_read_timeout(None).map_err(|e| e.to_string())?;
        Ok(followed(&mut BufReader::new(stream), most, &mut std::io::stdout(), &mut std::io::stderr()))
    })();
    let answer = answer.unwrap_or_else(|why: String| Answer::NotAsked { why });
    private::write(told, serde_json::to_string(&answer).map_err(|e| e.to_string())?).map_err(|e| fsio::io_error(told, &e))?;
    Ok(0)
}

/// Passes on what the step prints, at most `left` bytes, until its answer comes. A machine that is gone gives none.
fn followed(from: &mut dyn Read, mut left: u64, out: &mut dyn Write, errors: &mut dyn Write) -> Answer {
    loop {
        match vm_wire::part(from) {
            Ok(Part::Out(bytes)) => passed(&bytes, &mut left, out),
            Ok(Part::Errors(bytes)) => passed(&bytes, &mut left, errors),
            Ok(Part::End(answer)) => return answer,
            Err(_) => return Answer::BoxGone,
        }
    }
}

fn passed(bytes: &[u8], left: &mut u64, to: &mut dyn Write) {
    let most = usize::try_from(*left).unwrap_or(usize::MAX).min(bytes.len());
    *left -= most as u64;
    // drop: a log that cannot be written is told by whoever reads it, and the step goes on
    let _ = to.write_all(&bytes[..most]).and_then(|()| to.flush());
}

// ---------------------------------------------------------------------------------------------------------------
// the images

/// The image that the machine starts from: the programs of azci, and the folders where the rest is mounted.
fn start_image(own: &Path) -> Result<PathBuf, NoBox> {
    let folder = own.join("start");
    for name in vm_guest::EMPTY {
        let at = folder.join(name);
        fs::create_dir_all(&at).map_err(|e| fsio::io_error(&at, &e))?;
    }
    own_box::own_programs(&folder.join("programs"), None)?;
    let image = own.join("start.erofs");
    vm_image::write(&folder, &image).map_err(|e| format!("the image of the machine: {e}"))?;
    Ok(image)
}

/// The image of a layer, beside its folder. It is made once and goes with the layer.
fn layer_image(layer: &Path, say: &mut dyn FnMut(&str)) -> Result<PathBuf, String> {
    let image = layer.with_extension("erofs");
    let _held = fsio::lock_file_for(&layer.with_extension("image-lock"), Duration::from_secs(1200))?.ok_or("another job makes the image of the Ubuntu for too long")?;
    if !image.is_file() {
        say("the Ubuntu of the box is written into an image for virtual machines: once for each of its layers");
        written(layer, &image)?;
    }
    Ok(image)
}

/// Writes the image beside its name first: one that is there is whole.
fn written(folder: &Path, image: &Path) -> Result<(), String> {
    let part = image.with_extension(format!("part-{}", std::process::id()));
    crate::own_lane::remove_tree(&part)?;
    vm_image::write(folder, &part).map_err(|e| format!("the image of {}: {e}", folder.display()))?;
    fs::rename(&part, image).map_err(|e| fsio::io_error(image, &e))
}

/// What an image of a folder has in it.
#[derive(Serialize, Deserialize)]
struct Note {
    file: String,
    list: Vec<((usize, PathBuf), vm_files::Seen)>,
}

/// The image of a large folder with the list of what is in it, made anew when too much has changed since. What changed goes in as files.
fn folder_image(boxes: &Path, place: &Place, say: &mut dyn FnMut(&str)) -> Result<Option<(PathBuf, List)>, String> {
    let now = vm_files::look(std::slice::from_ref(place)).map_err(|e| e.to_string())?;
    let (all, _) = vm_files::differs(&List::new(), &now);
    if all < IMAGE_FROM {
        return Ok(None);
    }
    let folder = boxes.join(IMAGES);
    private::make_folder(&folder).map_err(|e| fsio::io_error(&folder, &e))?;
    let key = own_box::key(&[&place.folder.display().to_string()]);
    let note = folder.join(format!("{key}.json"));
    let _held = fsio::lock_file_for(&folder.join(format!("{key}.lock")), Duration::from_secs(1200))?.ok_or("another job makes the image of the same folder for too long")?;
    let there = fsio::read_text_capped(&note, 1 << 30).ok().and_then(|text| serde_json::from_str::<Note>(&text).ok());
    if let Some(there) = there {
        let (image, list) = (folder.join(&there.file), there.list.into_iter().collect::<List>());
        if vm_files::differs(&list, &now).0 <= IMAGE_FROM.max(all / 4) && image.is_file() {
            // the time of its last use, for the sweep
            private::write(&folder.join(format!("{key}.used")), "").map_err(|e| fsio::io_error(&note, &e))?;
            return Ok(Some((image, list)));
        }
        // a machine that runs keeps the file that it has open
        // drop: one that stays is found by the sweep
        let _ = fs::remove_file(&image);
    }
    say(&format!("{} ({} MB) is written into an image for virtual machines", place.folder.display(), all >> 20));
    let file = format!("{key}-{}.erofs", crate::clock::now_ms());
    written(&place.folder, &folder.join(&file))?;
    let text = serde_json::to_string(&Note { file: file.clone(), list: now.clone().into_iter().collect() }).map_err(|e| format!("the list of {}: {e}", place.folder.display()))?;
    private::write(&note, text).map_err(|e| fsio::io_error(&note, &e))?;
    private::write(&folder.join(format!("{key}.used")), "").map_err(|e| fsio::io_error(&note, &e))?;
    Ok(Some((folder.join(file), now)))
}

/// Takes the images of folders away that no job used for so many seconds, with their notes.
pub fn sweep(boxes: &Path, seconds: u64) {
    let folder = boxes.join(IMAGES);
    let age = |path: &Path| fs::metadata(path).and_then(|meta| meta.modified()).ok().and_then(|time| time.elapsed().ok()).map_or(0, |age| age.as_secs());
    let files: Vec<PathBuf> = fs::read_dir(&folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    for image in files.iter().filter(|path| path.extension().is_some_and(|end| end == "erofs")) {
        let Some(key) = image.file_name().and_then(|name| name.to_str()).and_then(|name| name.split('-').next()) else { continue };
        if age(&folder.join(format!("{key}.used"))) > seconds && age(image) > seconds {
            // drop: the next sweep finds it again
            let _ = fs::remove_file(image);
            let _ = fs::remove_file(folder.join(format!("{key}.json")));
        }
    }
}

#[cfg(test)]
#[path = "vm_host_test.rs"]
mod tests;
