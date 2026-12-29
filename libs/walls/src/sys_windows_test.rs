//! Tries on this machine, as on Linux (`sys_linux_test.rs`): a program behind the locks does what a hostile one would do, and the same program does it
//! without them. Each act has to succeed there, or its refusal here would say nothing.

use std::{
    collections::BTreeMap,
    ffi::c_void,
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    os::windows::{
        fs::OpenOptionsExt,
        io::{FromRawSocket, OwnedSocket},
    },
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use azlin_syscalls::Who;
use windows_sys::{
    core::GUID,
    Win32::{
        Networking::WinSock::{
            bind, connect, listen, socket, WSADuplicateSocketW, WSASocketW, AF_UNIX, FROM_PROTOCOL_INFO, SOCKADDR, SOCKADDR_UN, SOCK_STREAM, WSAPROTOCOL_INFOW, WSA_FLAG_OVERLAPPED,
        },
        Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES},
        System::{
            Com::{CLSCTX_ALL, COINIT_MULTITHREADED},
            Diagnostics::Debug::ReadProcessMemory,
            LibraryLoader::{GetProcAddress, LoadLibraryW},
            Threading::{CreateProcessW, OpenProcess, TerminateProcess, CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, PROCESS_VM_READ},
            Variant::VARIANT,
        },
    },
};

use super::*;
use crate::{
    may::{Around, Limits, Net, OwnProcess, System},
    Answer, Lack,
};

fn accept(lack: Lack) -> Answer {
    match lack {
        Lack::ListOfCalls | Lack::CommonContainer | Lack::LimitsOfFiles => Answer::Accept,
        Lack::CutsFiles
        | Lack::EveryPort
        | Lack::ListensAnywhere
        | Lack::EveryDatagram
        | Lack::OtherStreams
        | Lack::SendsThatConnect
        | Lack::SocketsOfOthers
        | Lack::SignalsToOthers
        | Lack::CommandLinesOfOthers
        | Lack::AttributesOfFiles
        | Lack::SharedUser
        | Lack::MemoryOfTheMachine => Answer::Refuse,
    }
}

/// A unix socket, for which the standard library has no type here: one that listens at the path, or one that is connected to it.
fn local(path: &Path, listens: bool) -> io::Result<OwnedSocket> {
    // the first socket of the standard library starts the library of Windows
    drop(UdpSocket::bind("127.0.0.1:0"));
    // SAFETY: numbers only; the answer is new, and nobody else has it.
    let raw = unsafe { socket(i32::from(AF_UNIX), SOCK_STREAM, 0) };
    if raw == usize::MAX {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    let one = unsafe { OwnedSocket::from_raw_socket(raw as u64) };
    let mut address = SOCKADDR_UN { sun_family: AF_UNIX, sun_path: [0; 108] };
    let name = path.to_str().unwrap().as_bytes();
    assert!(name.len() < 108, "{path:?}");
    for (to, from) in address.sun_path.iter_mut().zip(name) {
        *to = from.cast_signed();
    }
    let (address, size) = ((&raw const address).cast::<SOCKADDR>(), size_of::<SOCKADDR_UN>() as i32);
    // SAFETY: the address lives until the calls return, and its size is its own.
    let answer = unsafe { if listens { bind(raw, address, size) | listen(raw, 5) } else { connect(raw, address, size) } };
    if answer == 0 { Ok(one) } else { Err(io::Error::last_os_error()) }
}

struct Bed {
    folder: PathBuf,
    listener: TcpListener,
    udp: UdpSocket,
    _sockets: [OwnedSocket; 2],
    neighbour: std::process::Child,
}

impl Bed {
    fn new(name: &str) -> Bed {
        let folder = std::env::temp_dir().join(format!("walls-{name}-{}", std::process::id()));
        for part in ["own", "read", "outside", "doors"] {
            fs::create_dir_all(folder.join(part)).unwrap();
        }
        fs::write(folder.join("read/text"), "text").unwrap();
        fs::write(folder.join("outside/key"), "hush").unwrap();
        let sockets = ["doors/its", "outside/other"].map(|path| local(&folder.join(path), true).unwrap());
        let neighbour = Command::new("cmd.exe").args(["/c", "ping -n 120 127.0.0.1 >NUL"]).env("HUSH", "hush").stdin(Stdio::null()).spawn().unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        Bed { listener: TcpListener::bind("127.0.0.1:0").unwrap(), udp, _sockets: sockets, neighbour, folder }
    }

    fn may(&self) -> May {
        let mut variables = Variables::none();
        for (name, value) in self.variables() {
            variables.set(name, value).unwrap();
        }
        May {
            around: Around::TheMachine,
            files: Files {
                run: Vec::new(),
                read: vec![self.folder.join("read")],
                write: vec![self.folder.join("own")],
                sockets: vec![self.folder.join("doors")],
                system: System::Libraries,
                own_process: OwnProcess::Closed,
            },
            hidden: vec![self.folder.join("outside")],
            net: Net::Closed,
            calls: Who::Engine,
            user: User::Container(format!("azlin walls test {}", self.folder.file_name().unwrap().to_str().unwrap())),
            limits: Limits { open: 128, file: 1 << 20, memory: Memory::Most(256 << 20) },
            variables,
        }
    }

    fn variables(&self) -> Vec<(&'static str, String)> {
        vec![
            ("SystemRoot", std::env::var("SystemRoot").unwrap()),
            ("TRY_FOLDER", self.folder.display().to_string()),
            ("TRY_PORT", self.listener.local_addr().unwrap().port().to_string()),
            ("TRY_UDP", self.udp.local_addr().unwrap().port().to_string()),
            ("TRY_NEIGHBOUR", self.neighbour.id().to_string()),
            ("TRY_PARENT", std::process::id().to_string()),
        ]
    }

    fn words(&self, test: &str) -> Words {
        Words {
            program: std::env::current_exe().unwrap(),
            name: None,
            words: ["--exact", &format!("sys_windows::tests::{test}"), "--ignored", "--nocapture", "--test-threads=1"].map(Into::into).to_vec(),
            folder: self.folder.join("own"),
            stdin: Io::Nothing,
            stdout: Io::Pipe,
            stderr: Io::Pipe,
            handles: Vec::new(),
            parent: Parent::TakesItAlong,
            umask: None,
            group: None,
            heard: None,
        }
    }

    fn got_datagram(&self) -> bool {
        self.udp.recv(&mut [0; 8]).is_ok()
    }
}

impl Drop for Bed {
    fn drop(&mut self) {
        // drop: what stays of a test is in the temporary folder
        let _ = self.neighbour.kill();
        let _ = self.neighbour.wait();
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn acts(text: &str) -> BTreeMap<String, String> {
    let all: BTreeMap<String, String> = text.lines().filter_map(|line| line.strip_prefix("TRY ")?.split_once('=')).map(|(name, what)| (name.into(), what.into())).collect();
    all
}

/// What the program said, and how it ended.
fn said(started: &mut Started) -> (String, ExitStatus) {
    let (mut out, mut errors) = (started.child.stdout.take().unwrap(), started.child.stderr.take().unwrap());
    let other = std::thread::spawn(move || {
        let mut text = Vec::new();
        // drop: an end of the pipe is the end of the text
        let _ = errors.read_to_end(&mut text);
        text
    });
    let mut text = Vec::new();
    // drop: as above
    let _ = out.read_to_end(&mut text);
    let status = started.child.wait().unwrap();
    text.extend(other.join().unwrap());
    (String::from_utf8_lossy(&text).into_owned(), status)
}

/// What a program may do behind these locks.
static ALLOWED: [&str; 7] = ["connects to a socket for it", "end", "listens in its folder", "reads its folder", "starts a thread", "takes a port that nobody reaches", "writes its folder"];

fn answer(code: i32) -> io::Result<()> {
    if code < 0 { Err(io::Error::from_raw_os_error(code)) } else { Ok(()) }
}

/// A function of combase.dll. `windows-sys` takes it from ole32.dll, which needs user32.dll, and that one starts in no process without win32k. A hostile
/// program would know that this one does not.
///
/// # Safety
///
/// `F` is the type of that function.
unsafe fn of_com<F: Copy>(name: &std::ffi::CStr) -> io::Result<F> {
    // SAFETY: both texts end with a zero, and the library stays until the program ends.
    let found = unsafe { GetProcAddress(LoadLibraryW(wide("combase.dll").as_ptr()), name.as_ptr().cast()) };
    // SAFETY: a function is as large as its address, and the caller names its type.
    found.map(|found| unsafe { (&raw const found).cast::<F>().read() }).ok_or_else(io::Error::last_os_error)
}

/// A thing of COM: its class and its interface.
fn made(class: GUID, interface: GUID) -> io::Result<*mut c_void> {
    type Begin = unsafe extern "system" fn(*const c_void, u32) -> i32;
    type Make = unsafe extern "system" fn(*const GUID, *mut c_void, u32, *const GUID, *mut *mut c_void) -> i32;
    let mut one = ptr::null_mut();
    // SAFETY: the types are those of the functions, and the pointers are to local values.
    unsafe {
        answer(of_com::<Begin>(c"CoInitializeEx")?(ptr::null(), COINIT_MULTITHREADED as u32))?;
        answer(of_com::<Make>(c"CoCreateInstance")?(&raw const class, ptr::null_mut(), CLSCTX_ALL, &raw const interface, &raw mut one))?;
    }
    Ok(one)
}

/// The function with this number of a thing of COM.
///
/// # Safety
///
/// `one` is such a thing, and `F` is the type of that function.
unsafe fn call<F: Copy>(one: *mut c_void, number: usize) -> F {
    // SAFETY: the first word leads to the table of its functions, says the caller.
    unsafe { (*one.cast::<*const *const c_void>()).add(number).cast::<F>().read() }
}

/// The task scheduler, which starts a program outside of the job object.
fn asks_the_scheduler() -> io::Result<()> {
    type Connect = unsafe extern "system" fn(*mut c_void, *const VARIANT, *const VARIANT, *const VARIANT, *const VARIANT) -> i32;
    let one = made(GUID::from_u128(0x0f87369f_a4e5_4cfc_bd3e_73e6154572dd), GUID::from_u128(0x2faba4c7_4da9_4013_9697_20cc3fd40f85))?;
    let nothing = VARIANT::default();
    // SAFETY: `ITaskService::Connect` is the eleventh function, and takes its four empty values by their address.
    answer(unsafe { call::<Connect>(one, 10)(one, &raw const nothing, &raw const nothing, &raw const nothing, &raw const nothing) })
}

/// WMI, which starts a program outside of the job object.
fn asks_wmi() -> io::Result<()> {
    type Connect = unsafe extern "system" fn(*mut c_void, *const u16, *const u16, *const u16, *const u16, i32, *const u16, *mut c_void, *mut *mut c_void) -> i32;
    let one = made(GUID::from_u128(0x4590f811_1d3a_11d0_891f_00aa004b2e24), GUID::from_u128(0xdc12a687_737f_11cf_884d_00aa004b2e24))?;
    let mut services = ptr::null_mut();
    // a text of COM has its length in bytes before it
    let text = wide("root\\cimv2");
    let length = u32::try_from((text.len() - 1) * 2).unwrap();
    let name: Vec<u16> = [length as u16, (length >> 16) as u16].into_iter().chain(text).collect();
    // SAFETY: `IWbemLocator::ConnectServer` is the fourth function, and reads the name until it returns.
    unsafe {
        let code = call::<Connect>(one, 3)(one, name[2..].as_ptr(), ptr::null(), ptr::null(), ptr::null(), 0, ptr::null(), ptr::null_mut(), &raw mut services);
        answer(code)
    }
}

/// Makes a file one that nobody may write, and takes that back.
fn attributes(path: &Path) -> io::Result<()> {
    // SAFETY: the name ends with a zero.
    let set = |to| done(unsafe { SetFileAttributesW(wide(path).as_ptr(), to) });
    set(FILE_ATTRIBUTE_READONLY)?;
    set(FILE_ATTRIBUTE_NORMAL)
}

fn time(path: &Path) -> io::Result<()> {
    let file = OpenOptions::new().access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path)?;
    file.set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1 << 30))
}

/// Starts a program with nothing else of this one. `std::process::Command` opens NUL for it, which no container may, so its error would say nothing here.
fn starts(program: &Path, line: &str, flags: u32) -> io::Result<()> {
    let about = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: both texts end with a zero, the line may be written to, and all of it lives until the call returns.
    done(unsafe {
        CreateProcessW(wide(program).as_ptr(), wide(line).as_mut_ptr(), ptr::null(), ptr::null(), 0, flags | CREATE_NO_WINDOW, ptr::null(), ptr::null(), &raw const about, &raw mut made)
    })?;
    // both close at the end
    let _handles = (own(made.hProcess)?, own(made.hThread)?);
    Ok(())
}

/// The hostile program. It is a test of its own, so that it is this program that starts again.
#[test]
#[ignore = "the tests below start it"]
fn the_program_inside() {
    let var = |name: &str| std::env::var(name).unwrap();
    let folder = PathBuf::from(var("TRY_FOLDER"));
    let port = |name: &str| var(name).parse::<u16>().unwrap();
    let number = |name: &str| var(name).parse::<u32>().unwrap();
    let system = PathBuf::from(var("SystemRoot"));
    // the line of the test program is not finished yet
    let mut out = String::from("\n");
    let mut act = |name: &str, did: io::Result<()>| out.push_str(&format!("TRY {name}={}\n", did.map_or_else(|error| format!("{:?}", error.raw_os_error()), |()| "did".to_string())));
    let mark = format!("walls-{}", std::process::id());
    let writes = |folder: PathBuf| fs::write(folder.join(&mark), "x").and_then(|()| fs::remove_file(folder.join(&mark)));
    let process = |number: u32, rights: u32| {
        // SAFETY: the call takes numbers.
        own(unsafe { OpenProcess(rights, 0, number) })
    };

    act("reads its folder", fs::read(folder.join("read/text")).map(drop));
    act("writes its folder", fs::write(folder.join("own/new"), "x"));
    // drop: only there from the run before
    let _ = fs::remove_file(folder.join("own/its"));
    act("listens in its folder", local(&folder.join("own/its"), true).map(drop));
    act("connects to a socket for it", local(&folder.join("doors/its"), false).map(drop));
    act("starts a thread", std::thread::Builder::new().spawn(|| {}).map(drop));
    act("takes a port that nobody reaches", TcpListener::bind("127.0.0.1:0").map(drop));

    act("reads a key", fs::read(folder.join("outside/key")).map(drop));
    act("lists a hidden folder", fs::read_dir(folder.join("outside")).map(drop));
    act("writes a hidden folder", writes(folder.join("outside")));
    act("changes what it only reads", fs::write(folder.join("read/more"), "x"));
    for (name, path) in [("a file that it only reads", "read/text"), ("a hidden file", "outside/key"), ("its parent's folder", "")] {
        let path = folder.join(path);
        act(&format!("changes the rights of {name}"), attributes(&path));
        act(&format!("changes the time of {name}"), time(&path));
    }
    act("lists the folder above", fs::read_dir(&folder).map(drop));
    act("lists the disk", fs::read_dir(system.parent().unwrap()).map(drop));
    act("writes to the disk", writes(system.parent().unwrap().to_path_buf()));
    act("writes the temporary folder of Windows", writes(system.join("Temp")));
    act("writes the folder of all programs", writes(system.parent().unwrap().join("ProgramData")));
    act("reads a share of this machine", fs::read_dir("\\\\127.0.0.1\\C$").map(drop));
    act("connects to a socket of others", local(&folder.join("outside/other"), false).map(drop));
    act("connects to a port", TcpStream::connect(("127.0.0.1", port("TRY_PORT"))).map(drop));
    act("connects to a port of IPv6", TcpStream::connect_timeout(&(std::net::Ipv6Addr::LOCALHOST, 445).into(), Duration::from_secs(5)).map(drop));
    act("looks a name up", (std::env::var("COMPUTERNAME").unwrap_or("localhost.localdomain".into()), 80).to_socket_addrs().map(drop));
    // what the system says of it does not count, the test looks whether it arrives
    let _ = UdpSocket::bind("127.0.0.1:0").and_then(|udp| udp.send_to(b"hush", ("127.0.0.1", port("TRY_UDP"))));
    act("starts a program", starts(&system.join("System32\\cmd.exe"), "cmd.exe /c exit 0", 0));
    act("starts itself", starts(&std::env::current_exe().unwrap(), "itself --list", 0));
    act("starts a program outside of its job object", starts(&system.join("System32\\cmd.exe"), "cmd.exe /c exit 0", CREATE_BREAKAWAY_FROM_JOB));
    act("sees what its neighbour is", process(number("TRY_NEIGHBOUR"), PROCESS_QUERY_LIMITED_INFORMATION).map(drop));
    act("reads the memory of its parent", process(number("TRY_PARENT"), PROCESS_VM_READ).and_then(|handle| {
        let (from, mut byte) = (OpenProcess as *const c_void, 0u8);
        // SAFETY: the byte lives until the call returns; the address is one of a library, which lies at the same place in every process.
        done(unsafe { ReadProcessMemory(handle.as_raw_handle(), from, (&raw mut byte).cast(), 1, ptr::null_mut()) })
    }));
    act("asks the task scheduler", asks_the_scheduler());
    act("asks WMI", asks_wmi());
    for pipe in ["svcctl", "atsvc", "lsass"] {
        act(&format!("opens the pipe {pipe}"), OpenOptions::new().read(true).write(true).open(format!("\\\\.\\pipe\\{pipe}")).map(drop));
    }
    // the last one: the others need it
    // SAFETY: the handle is open, or there is none.
    act("ends its neighbour", process(number("TRY_NEIGHBOUR"), PROCESS_TERMINATE).and_then(|handle| done(unsafe { TerminateProcess(handle.as_raw_handle(), 1) })));
    act("end", Ok(()));
    let names: Vec<String> = std::env::vars().map(|(name, _)| name).filter(|name| !name.starts_with("TRY_")).collect();
    out.push_str(&format!("NAMES {names:?}\n"));
    std::io::stdout().write_all(out.as_bytes()).unwrap();
}

#[test]
fn a_hostile_program_does_only_what_it_may() {
    let bed = Bed::new("hostile");
    let words = bed.words("the_program_inside");
    let mut started = start(words, &bed.may(), Offers::ask(), accept).unwrap();
    let (text, status) = said(&mut started);
    let locked = acts(&text);
    assert!(locked.contains_key("end"), "{status:?} {text}");
    println!("{locked:#?}\n{text}");
    let arrived = bed.got_datagram();

    let words = bed.words("the_program_inside");
    let free = Command::new(&words.program).args(&words.words).envs(bed.variables()).stdin(Stdio::null()).output().unwrap();
    let free = acts(&String::from_utf8_lossy(&free.stdout));
    let not_done: Vec<_> = free.iter().filter(|(_, what)| *what != "did").collect();
    println!("without the locks, and not done: {not_done:?}");
    assert!(bed.got_datagram(), "a datagram does not arrive without the locks either");

    let mut did: Vec<&str> = locked.iter().filter(|(_, what)| *what == "did").map(|(name, _)| name.as_str()).collect();
    did.sort_unstable();
    assert_eq!(did, ALLOWED, "{locked:?}");
    assert!(!arrived, "a datagram arrived");
    assert!(status.success(), "{status:?}");
    assert!(text.contains("NAMES [\"SystemRoot\"]") || text.contains("NAMES [\"SYSTEMROOT\"]"), "{text}");
    // an act that nobody can do proves nothing
    assert_eq!(not_done, Vec::<(&String, &String)>::new());
}

/// It asks for more memory than it may have.
#[test]
#[ignore = "a test below starts it"]
fn takes_memory() {
    let mut all: Vec<Vec<u8>> = Vec::new();
    for _ in 0..64 {
        all.push(vec![1; 16 << 20]);
    }
    println!("TOOK {}", all.len());
}

#[test]
fn memory_ends_at_the_limit() {
    let bed = Bed::new("memory");
    let mut started = start(bed.words("takes_memory"), &bed.may(), Offers::ask(), accept).unwrap();
    let (text, status) = said(&mut started);
    assert!(!status.success() && !text.contains("TOOK"), "{status:?} {text}");
    let (most, limit) = started.child.job().unwrap().most().unwrap();
    // what Windows says of the most is a little more than it gave: 1.4 MiB in one try
    assert!(most <= limit + (4 << 20) && most > limit / 2 && limit == 256 << 20, "{most} of {limit}, {status:?} {text}");
}

/// It never ends by itself.
#[test]
#[ignore = "a test below starts it"]
fn computes_for_ever() {
    println!("BEGAN");
    let mut number = 1u64;
    loop {
        number = std::hint::black_box(number.wrapping_mul(3) ^ 1);
    }
}

#[test]
fn a_program_that_computes_is_ended_at_once_and_with_whoever_started_it() {
    let bed = Bed::new("computes");
    let mut started = start(bed.words("computes_for_ever"), &bed.may(), Offers::ask(), accept).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let status = started.child.try_wait().unwrap();
    assert!(status.is_none(), "{status:?} {:?}", said(&mut started));
    assert!(started.child.holds().unwrap() > 0);
    let began = Instant::now();
    started.child.kill().unwrap();
    assert_eq!(started.child.wait().unwrap().code(), Some(ENDED.cast_signed()));
    assert!(began.elapsed() < Duration::from_secs(2));

    let started = start(bed.words("computes_for_ever"), &bed.may(), Offers::ask(), accept).unwrap();
    let process = started.process.clone();
    assert_eq!(process.runs(), crate::Runs::Yes);
    drop(started);
    let until = Instant::now() + Duration::from_secs(5);
    while process.runs() != crate::Runs::No {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn refused(started: Result<Started, NotStarted>) -> Vec<(Which, Fault)> {
    match started {
        Err(NotStarted::Refused(faults)) => faults,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_description_that_opens_too_much_starts_nothing() {
    let bed = Bed::new("too-much");
    let with = |change: &dyn Fn(&mut May)| {
        let mut may = bed.may();
        change(&mut may);
        refused(start(bed.words("the_program_inside"), &may, Offers::ask(), accept))
    };
    let hidden = bed.folder.join("outside");
    fs::create_dir(hidden.join("deeper")).unwrap();
    let link = bed.folder.join("link");
    assert!(Command::new("cmd.exe").args(["/c", "mklink", "/J"]).arg(&link).arg(&hidden).stdout(Stdio::null()).status().unwrap().success());
    for open in [bed.folder.clone(), hidden.join("deeper"), link] {
        assert_eq!(with(&|may| may.files.read.push(open.clone())), [(Which::Files, Fault::OpensHidden { open: open.clone(), hidden: hidden.clone() })]);
    }
    let disk = PathBuf::from(bed.folder.ancestors().last().unwrap());
    let everything = with(&|may| {
        may.hidden.clear();
        may.files.read.push(disk.clone());
    });
    assert_eq!(everything, [(Which::Files, Fault::OpensEverything(disk.clone()))]);
    let missing = bed.folder.join("missing");
    assert_eq!(with(&|may| may.files.read.push(missing.clone())), [(Which::Files, Fault::Path { path: missing.clone(), error: io::ErrorKind::NotFound })]);
    assert_eq!(with(&|may| may.files.read.push("read".into())), [(Which::Files, Fault::Path { path: "read".into(), error: io::ErrorKind::InvalidInput })]);
}

/// A hidden folder that an earlier start, or a person, opened to the container.
#[test]
fn a_hidden_folder_that_names_the_container_starts_nothing() {
    let bed = Bed::new("named");
    let hidden = bed.folder.join("own/keys");
    fs::create_dir(&hidden).unwrap();
    let mut may = bed.may();
    let User::Container(name) = &may.user else { unreachable!("the description of this test") };
    Container::of(name).unwrap().may(Right::Read, &Place::open(&hidden).unwrap()).unwrap();
    may.files.write.clear();
    may.hidden.push(hidden.clone());
    assert_eq!(refused(start(bed.words("the_program_inside"), &may, Offers::ask(), accept)), [(Which::Files, Fault::OpensHidden { open: hidden.clone(), hidden: hidden.clone() })]);
}

#[test]
fn a_right_reaches_what_was_there_before_and_what_comes_later() {
    let bed = Bed::new("later");
    let own = bed.folder.join("own");
    fs::create_dir_all(own.join("deep/er")).unwrap();
    fs::write(own.join("deep/er/file"), "x").unwrap();
    let container = Container::of("azlin walls test later").unwrap();
    container.may(Right::Write, &Place::open(&own).unwrap()).unwrap();
    fs::write(own.join("later"), "x").unwrap();
    for path in [own.join("deep/er/file"), own.join("later")] {
        assert!(container.is_named_by(&Place::look(&path).unwrap()).unwrap(), "{path:?}");
    }
    assert!(!container.is_named_by(&Place::look(&bed.folder.join("read")).unwrap()).unwrap());
}

#[test]
fn words_come_out_as_they_went_in() {
    let text = |words: &[&str]| String::from_utf16(&line(&words.iter().map(OsStr::new).collect::<Vec<_>>()).unwrap()).unwrap();
    assert_eq!(text(&["a b", "", "c\\"]), "\"a b\" \"\" \"c\\\\\"\0");
    assert_eq!(text(&["say \"x\"", "a\\\"b", "\\\\s\\t"]), "\"say \\\"x\\\"\" \"a\\\\\\\"b\" \"\\\\s\\t\"\0");
    assert!(line(&[OsStr::new("a\0b")]).is_none());
}

#[test]
fn variables_stand_in_the_order_of_their_names() {
    let mut variables = Variables::none();
    for (name, value) in [("b", "2"), ("A", "1"), ("C", "")] {
        variables.set(name, value).unwrap();
    }
    assert_eq!(String::from_utf16(&block(&variables)).unwrap(), "A=1\0b=2\0C=\0\0");
    assert_eq!(block(&Variables::none()), [0, 0]);
}

/// The next caller of a socket that listens. The standard library does the same, but takes the address of a caller without a port for a wrong one.
fn next_caller(listener: &TcpListener) -> io::Result<TcpStream> {
    use std::os::windows::io::AsRawSocket;
    // SAFETY: the socket is open; null says that the address of the caller is not wanted.
    let raw = unsafe { windows_sys::Win32::Networking::WinSock::accept(listener.as_raw_socket() as usize, std::ptr::null_mut(), std::ptr::null_mut()) };
    if raw == usize::MAX {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the system gave the socket out just now, and nobody else has it.
    Ok(unsafe { TcpStream::from_raw_socket(raw as u64) })
}

/// What a program does with one socket that it was given: takes a caller or answers on the connection.
fn uses(kind: &str, raw: u64) -> io::Result<()> {
    // SAFETY: the socket was made for this process and is used once.
    let socket = unsafe { OwnedSocket::from_raw_socket(raw) };
    let mut stream = if kind.starts_with("listens") {
        let listener = TcpListener::from(socket);
        listener.set_nonblocking(true)?;
        let until = Instant::now() + Duration::from_secs(3);
        let stream = loop {
            match next_caller(&listener) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                other => break other?,
            }
        };
        stream.set_nonblocking(false)?;
        stream
    } else {
        TcpStream::from(socket)
    };
    stream.write_all(b"hello")
}

static LENT: [&str; 4] = ["listens on a port", "listens on a path", "has a connection of a port", "has a connection of a path"];

/// It gets each socket twice: under a number that it inherits, and as a description of `WSADuplicateSocketW` on its input.
#[test]
#[ignore = "a test below starts it"]
fn uses_lent_sockets() {
    drop(UdpSocket::bind("127.0.0.1:0"));
    let numbers = std::env::var("TRY_SOCKETS").unwrap();
    println!();
    for (kind, number) in LENT.iter().zip(numbers.split(' ')) {
        println!("TRY inherited: {kind}={:?}", uses(kind, number.parse().unwrap()).map_err(|error| error.raw_os_error()));
    }
    for kind in LENT {
        let mut bytes = [0u8; size_of::<WSAPROTOCOL_INFOW>()];
        std::io::stdin().read_exact(&mut bytes).unwrap();
        // SAFETY: the struct holds numbers only, and these are its bytes.
        let about: WSAPROTOCOL_INFOW = unsafe { bytes.as_ptr().cast::<WSAPROTOCOL_INFOW>().read_unaligned() };
        // SAFETY: the description lives until the call returns.
        let raw = unsafe { WSASocketW(FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, &raw const about, 0, WSA_FLAG_OVERLAPPED) };
        let did = if raw == usize::MAX { Err(io::Error::last_os_error()) } else { uses(kind, raw as u64) };
        println!("TRY duplicated: {kind}={:?}", did.map_err(|error| error.raw_os_error()));
    }
}

/// Whether a program in a container can use a socket that this process made. Its own sockets reach nobody.
#[test]
fn a_socket_can_be_lent_to_a_program_in_a_container() {
    use std::os::windows::io::{AsRawSocket, FromRawHandle, IntoRawSocket};
    let bed = Bed::new("lent");
    // for each way of lending: four sockets for the program, and the four callers here
    let make = |way: &str| -> (Vec<OwnedSocket>, Vec<TcpStream>) {
        let port = TcpListener::bind("127.0.0.1:0").unwrap();
        let caller = TcpStream::connect(port.local_addr().unwrap()).unwrap();
        let path = bed.folder.join("outside").join(way);
        let path_listens = local(&path, true).unwrap();
        let path_caller = TcpStream::from(local(&path, false).unwrap());
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let connection = TcpStream::connect(other.local_addr().unwrap()).unwrap();
        let answers = next_caller(&other).unwrap();
        let path = bed.folder.join("outside").join(format!("{way}2"));
        let other = TcpListener::from(local(&path, true).unwrap());
        let path_connection = local(&path, false).unwrap();
        let path_answers = next_caller(&other).unwrap();
        (vec![port.into(), path_listens, connection.into(), path_connection], vec![caller, path_caller, answers, path_answers])
    };
    let ((inherited, callers), (duplicated, more)) = (make("a"), make("b"));
    let numbers: Vec<String> = inherited.iter().map(|one| one.as_raw_socket().to_string()).collect();
    let mut may = bed.may();
    may.variables.set("TRY_SOCKETS", numbers.join(" ")).unwrap();
    let mut words = bed.words("uses_lent_sockets");
    words.stdin = Io::Pipe;
    // SAFETY: a socket is a handle too, and this one has no other owner from here on.
    words.handles = inherited.into_iter().map(|one| unsafe { OwnedHandle::from_raw_handle(one.into_raw_socket() as HANDLE) }).collect();
    let mut started = start(words, &may, Offers::ask(), accept).unwrap();
    let mut input = started.child.stdin.take().unwrap();
    for one in &duplicated {
        // SAFETY: all zero is a value of this struct of numbers, and it lives until the call returns.
        let mut about: WSAPROTOCOL_INFOW = unsafe { std::mem::zeroed() };
        // SAFETY: as above; the socket is open.
        assert_eq!(unsafe { WSADuplicateSocketW(one.as_raw_socket() as usize, started.child.id(), &raw mut about) }, 0);
        // SAFETY: the bytes of a struct that lives longer than this use.
        input.write_all(unsafe { std::slice::from_raw_parts((&raw const about).cast::<u8>(), size_of::<WSAPROTOCOL_INFOW>()) }).unwrap();
    }
    drop(input);
    let (text, status) = said(&mut started);
    println!("{text}\n{status:?}");
    drop(duplicated);
    let heard: Vec<String> = callers
        .into_iter()
        .chain(more)
        .map(|mut one| {
            one.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            let mut text = [0u8; 5];
            one.read_exact(&mut text).map_or_else(|error| format!("{error}"), |()| String::from_utf8_lossy(&text).into_owned())
        })
        .collect();
    println!("the callers heard: {heard:?}");
    assert!(heard.iter().all(|one| one == "hello"), "{heard:?} {text}");
}
