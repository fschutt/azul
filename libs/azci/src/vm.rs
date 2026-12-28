//! The third lock: a small virtual machine of its own for one job, with a kernel of its own in it (`--secure`).
//!
//! The box of a native job, the users and the rights are all kept by one kernel, so one hole in it opens them together. In a virtual machine the job
//! meets a second kernel first, and the box of today stands inside of that. The program that makes the machine is Firecracker, unchanged, and it
//! stands in a box of azci too (`vm_host.rs`).
//!
//! It is off unless somebody asks for it, because it takes memory and a server that lets its user have `/dev/kvm`. Who asks and cannot have it is
//! refused before anything starts, with the reason: there is never a job with two locks that was asked to have three.
//!
//! The parts: `vm_image.rs` writes the images that a machine reads, `vm_files.rs` carries what changed in and out, `vm_wire.rs` is what the two sides say
//! to each other, `vm_host.rs` the side of this machine and `vm_guest.rs` the first program inside.

use std::{
    fmt, fs,
    path::{Path, PathBuf},
};

/// Whether a job was asked to have a machine of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Secure {
    #[default]
    Off,
    On,
}

impl Secure {
    /// Asked for at one place or at another: nobody can take it back that somebody else asked for.
    pub fn or(self, other: Secure) -> Secure {
        match (self, other) {
            (Secure::Off, Secure::Off) => Secure::Off,
            (Secure::On, _) | (_, Secure::On) => Secure::On,
        }
    }
}

/// The switch on the command line, and what is said to who gives it without the one that it belongs to.
pub const FLAG: &str = "--secure";
pub const ALONE: &str = "--secure gives a native job a virtual machine of its own: it goes with --native";

/// Whether this installation may use machines of their own. The one place that is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum May {
    Yes,
}

pub fn may_use() -> May {
    May::Yes
}

/// What stands between a job, or an app, and this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Locks {
    /// The box and the user. With the reason why there is no third one here.
    Two(Lack),
    /// The same, and a virtual machine of its own when it is asked for.
    Three,
}

impl Locks {
    /// The words of every list and page.
    pub fn words(&self) -> &'static str {
        match self {
            Locks::Two(_) => "2 locks",
            Locks::Three => "3 locks (own virtual machine)",
        }
    }
}

/// What this machine lacks for a virtual machine of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lack {
    /// Another system than Linux, or another processor than x86-64 and ARM64.
    System,
    /// There is no `/dev/kvm`: `rented` when this machine is a virtual one itself.
    Device { rented: bool },
    /// It is there, and this user may not open it.
    Right,
    /// It opens and does not answer as KVM does.
    Answer(String),
    /// The program that makes the machine is not here.
    Program(PathBuf),
    /// The kernel for the inside is not here.
    Kernel(PathBuf),
}

impl fmt::Display for Lack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Lack::System => f.write_str("a virtual machine of its own needs Linux on x86-64 or ARM64"),
            Lack::Device { rented: true } => f.write_str("this server has no /dev/kvm: it is a virtual machine itself, and its provider does not pass virtualisation on. A dedicated server has it"),
            Lack::Device { rented: false } => f.write_str("this server has no /dev/kvm: virtualisation is switched off in its firmware, or its kernel has no KVM"),
            Lack::Right => f.write_str("this user may not open /dev/kvm. The administrator changes that once: sudo usermod -aG kvm USER"),
            Lack::Answer(why) => write!(f, "/dev/kvm does not answer: {why}"),
            Lack::Program(at) => write!(f, "the program for virtual machines is missing: {}", at.display()),
            Lack::Kernel(at) => write!(f, "the kernel for virtual machines is missing: {}", at.display()),
        }
    }
}

/// The two files that a machine is made with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    pub program: PathBuf,
    pub kernel: PathBuf,
}

/// The folder of the two files, below the one of azci.
pub const FOLDER: &str = "machine";
/// The variable that names another folder for them.
pub const FOLDER_VARIABLE: &str = "AZCI_MACHINE_FILES";

/// The files for a machine when this user can start one here now. `/dev/kvm` is opened and asked, not only seen.
pub fn ready(store: &Path) -> Result<Files, Lack> {
    if !cfg!(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))) {
        return Err(Lack::System);
    }
    asked(Path::new("/dev/kvm"))?;
    let folder = std::env::var_os(FOLDER_VARIABLE).filter(|name| !name.is_empty()).map_or_else(|| store.join(FOLDER), PathBuf::from);
    files_in(&folder)
}

/// The same for a job that has to have a machine of its own: without the files it does not start.
pub fn demanded(store: &Path) -> Result<Files, Lack> {
    match may_use() {
        May::Yes => ready(store),
    }
}

/// What is said to a job that has to have one and cannot.
pub fn refusal(lack: &Lack) -> String {
    format!("the job asks for a virtual machine of its own (--secure, or native.secure in azci.json) and does not start: {lack}")
}

/// The locks that a job can have here. One function for the scheduler, the check of the machine and the pages.
pub fn locks(store: &Path) -> Locks {
    match ready(store) {
        Ok(_) => Locks::Three,
        Err(lack) => Locks::Two(lack),
    }
}

fn files_in(folder: &Path) -> Result<Files, Lack> {
    let files = Files { program: folder.join("firecracker"), kernel: folder.join("kernel") };
    if !files.program.is_file() {
        return Err(Lack::Program(files.program));
    }
    if !files.kernel.is_file() {
        return Err(Lack::Kernel(files.kernel));
    }
    Ok(files)
}

/// Opens the device and asks it for its version, which is 12 since 2007.
fn asked(device: &Path) -> Result<(), Lack> {
    let file = match fs::OpenOptions::new().read(true).write(true).open(device) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let rented = fs::read_to_string("/proc/cpuinfo").is_ok_and(|text| text.lines().any(|line| line.starts_with("flags") && line.split_whitespace().any(|flag| flag == "hypervisor")));
            return Err(Lack::Device { rented });
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return Err(Lack::Right),
        Err(e) => return Err(Lack::Answer(e.to_string())),
    };
    match version(&file) {
        Ok(12) => Ok(()),
        Ok(other) => Err(Lack::Answer(format!("version {other} instead of 12"))),
        Err(e) => Err(Lack::Answer(e.to_string())),
    }
}

#[cfg(target_os = "linux")]
fn version(file: &fs::File) -> std::io::Result<i32> {
    use std::os::fd::AsRawFd;
    const KVM_GET_API_VERSION: libc::c_ulong = 0xAE00;
    // SAFETY: the call takes no argument and gives a number.
    let said = unsafe { libc::ioctl(file.as_raw_fd(), KVM_GET_API_VERSION as _, 0) };
    if said < 0 { Err(std::io::Error::last_os_error()) } else { Ok(said) }
}

#[cfg(not(target_os = "linux"))]
fn version(_: &fs::File) -> std::io::Result<i32> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
#[path = "vm_test.rs"]
mod tests;
