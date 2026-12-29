//! What this program asks of the kernel and of systemd. A test brings a system of its own, and its disks are files.

#![allow(unsafe_code)]

use std::{
    fs::{self, File, OpenOptions},
    io,
    path::Path,
    time::Duration,
};

use azlin_known::{Read, Why};
use azlin_orders::server::system_program;

use crate::RestartNo;

/// Who answers when a disk is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The disk itself. Buffers and lengths then have to fit its sectors, also for writing.
    Disk,
    /// The memory of the kernel, when it has the bytes.
    Memory,
}

/// What the program `ip` is asked about the network of the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The addresses of all cards.
    Addresses,
    /// The routers for IPv4.
    Routes,
    /// The routers for IPv6.
    Routes6,
}

impl Asked {
    /// With `-o` each answer is one line.
    fn words(self) -> &'static [&'static str] {
        match self {
            Asked::Addresses => &["-o", "address", "show"],
            Asked::Routes => &["-o", "route", "show", "default"],
            Asked::Routes6 => &["-o", "-6", "route", "show", "default"],
        }
    }
}

pub trait System {
    /// What the program `ip` prints. [`Read::NotThere`] when the server does not have it.
    fn network(&self, what: Asked) -> Read<String>;

    /// Opens a disk for reading.
    ///
    /// # Errors
    ///
    /// The kernel refused it.
    fn open(&self, disk: &Path) -> io::Result<File>;

    /// Opens a disk for writing, for this program alone. The kernel refuses that while the disk or a part of it is mounted, a part of a RAID or used in
    /// another way, and while it is open nobody can begin to use it.
    ///
    /// # Errors
    ///
    /// The kernel refused it. [`io::ErrorKind::ResourceBusy`]: the disk is in use.
    fn open_alone(&self, disk: &Path) -> io::Result<File>;

    /// Whether nobody has this disk or partition for himself: it is opened for reading, as [`System::open_alone`] would, and closed again.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::ResourceBusy`]: somebody has it. With another error nobody knows.
    fn is_free(&self, device: &Path) -> io::Result<()>;

    /// The numbers of an open disk, for example `8:0`.
    ///
    /// # Errors
    ///
    /// It is no disk.
    fn device(&self, disk: &File) -> io::Result<String>;

    /// Where reading gets the bytes from now on. The memory of the kernel still has what was written a moment ago, also when the disk did not take it.
    ///
    /// # Errors
    ///
    /// The kernel refused it. What is read then says nothing about the disk.
    fn read_from(&self, disk: &File, from: Source) -> io::Result<()>;

    /// The kernel reads the partition table again.
    ///
    /// # Errors
    ///
    /// The kernel refused it, for example because a partition is in use.
    fn new_partitions(&self, disk: &File) -> io::Result<()>;

    /// Ends a RAID. `state` is the file of the kernel for it, `/sys/block/md127/md/array_state`.
    ///
    /// # Errors
    ///
    /// The kernel refused it, for example because the RAID is mounted.
    fn end_array(&self, state: &Path) -> io::Result<()>;

    /// Ends a volume, by the name that the kernel has for it, for example `vg0-root`. Nothing is written to it or to its disk.
    ///
    /// # Errors
    ///
    /// The kernel refused it, for example because the volume is mounted.
    fn end_volume(&self, name: &str) -> io::Result<()>;

    /// Moves the memory that lies on this device back, and uses the device no more.
    ///
    /// # Errors
    ///
    /// The kernel refused it, for example because the memory has no room for it.
    fn end_swap(&self, device: &Path) -> io::Result<()>;

    /// A moment until something is tried again.
    fn wait(&self);

    /// Starts the machine again in a moment, so that the answer can still go out.
    ///
    /// # Errors
    ///
    /// [`RestartNo::NotStarted`].
    fn restart(&self) -> Result<(), RestartNo>;
}

/// The machine that the program runs on.
pub struct Real;

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        ffi::CString,
        fs::OpenOptions,
        io,
        os::{
            fd::AsRawFd as _,
            unix::{
                ffi::OsStrExt as _,
                fs::{FileTypeExt as _, MetadataExt as _},
            },
        },
        path::Path,
    };

    use super::{File, Source};

    /// `BLKRRPART` of `linux/fs.h`.
    const READ_THE_TABLE_AGAIN: u32 = 0x125f;
    /// `DM_DEV_REMOVE` of `linux/dm-ioctl.h`.
    const REMOVE_A_VOLUME: u32 = 0xc138_fd04;

    /// `struct dm_ioctl` of `linux/dm-ioctl.h`, 312 bytes long. Everything that this program does not name is zero.
    #[repr(C, align(8))]
    pub struct VolumeRequest(pub [u8; 312]);

    impl VolumeRequest {
        pub fn of(name: &str) -> io::Result<VolumeRequest> {
            let mut bytes = [0; 312];
            // version 4.0.0, and the length of the whole
            bytes[..4].copy_from_slice(&4_u32.to_ne_bytes());
            bytes[12..16].copy_from_slice(&312_u32.to_ne_bytes());
            // 128 bytes for the name, the last one a zero
            let place = &mut bytes[48..48 + 127];
            if name.is_empty() || name.len() > place.len() || name.contains('\0') {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            place[..name.len()].copy_from_slice(name.as_bytes());
            Ok(VolumeRequest(bytes))
        }
    }

    pub fn device(disk: &File) -> io::Result<String> {
        let about = disk.metadata()?;
        if !about.file_type().is_block_device() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let number = about.rdev();
        Ok(format!(
            "{}:{}",
            rustix::fs::major(number),
            rustix::fs::minor(number)
        ))
    }

    pub fn read_from(disk: &File, from: Source) -> io::Result<()> {
        let mut flags = rustix::fs::fcntl_getfl(disk)?;
        flags.set(rustix::fs::OFlags::DIRECT, from == Source::Disk);
        Ok(rustix::fs::fcntl_setfl(disk, flags)?)
    }

    fn checked(answer: libc::c_int) -> io::Result<()> {
        match answer {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub fn new_partitions(disk: &File) -> io::Result<()> {
        // SAFETY: the call takes an open file and no pointer. On a file that is no disk it is an error.
        checked(unsafe { libc::ioctl(disk.as_raw_fd(), READ_THE_TABLE_AGAIN as _) })
    }

    pub fn end_volume(name: &str) -> io::Result<()> {
        let mut request = VolumeRequest::of(name)?;
        let control = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/mapper/control")?;
        // SAFETY: the kernel reads and writes at most the 312 bytes that the request says it has. They live until the call returns.
        checked(unsafe {
            libc::ioctl(
                control.as_raw_fd(),
                REMOVE_A_VOLUME as _,
                request.0.as_mut_ptr(),
            )
        })
    }

    pub fn end_swap(device: &Path) -> io::Result<()> {
        let device = CString::new(device.as_os_str().as_bytes())?;
        // SAFETY: a text that ends with a zero and lives until the call returns.
        checked(unsafe { libc::swapoff(device.as_ptr()) })
    }

    /// The kernel starts the machine again in three seconds, without the services of the system. By then the answer of this program has gone out.
    pub fn restart() -> io::Result<()> {
        // SAFETY: after a fork the new process may call only functions that need no lock and no memory of their own. Each one here goes straight to the
        // kernel, with plain numbers. The new process never returns from here.
        unsafe {
            match libc::fork() {
                -1 => Err(io::Error::last_os_error()),
                0 => {
                    // the connection of the app ends only when nobody holds its three files any more
                    libc::setsid();
                    for file in 0..3 {
                        libc::close(file);
                    }
                    libc::sleep(3);
                    libc::sync();
                    libc::reboot(libc::RB_AUTOBOOT);
                    libc::_exit(1)
                }
                _ => Ok(()),
            }
        }
    }
}

/// Only Linux gives a disk in this way. The program compiles on a Mac for its tests, whose disks are files.
#[cfg(not(target_os = "linux"))]
mod linux {
    use std::{io, path::Path};

    use super::{File, Source};

    pub fn end_volume(_name: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn end_swap(_device: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn restart() -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn device(_disk: &File) -> io::Result<String> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn read_from(_disk: &File, _from: Source) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn new_partitions(_disk: &File) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

fn opened(options: &mut OpenOptions, flags: i32, disk: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    options.custom_flags(flags | libc::O_NOFOLLOW).open(disk)
}

impl System for Real {
    fn network(&self, what: Asked) -> Read<String> {
        system_program("ip", what.words(), Duration::from_secs(20)).and_then(|run| {
            let printed = match run.run() {
                Ok(ran) if ran.went_well() => ran.out.whole().map(<[u8]>::to_vec).ok(),
                Ok(_) | Err(_) => None,
            };
            match printed.map(String::from_utf8) {
                Some(Ok(text)) => Read::Known(text),
                Some(Err(_)) => Read::NotKnown(Why::Unreadable),
                None => Read::NotKnown(Why::NoAnswer),
            }
        })
    }

    fn open(&self, disk: &Path) -> io::Result<File> {
        opened(OpenOptions::new().read(true), 0, disk)
    }

    fn open_alone(&self, disk: &Path) -> io::Result<File> {
        opened(
            OpenOptions::new().read(true).write(true),
            libc::O_EXCL,
            disk,
        )
    }

    fn is_free(&self, device: &Path) -> io::Result<()> {
        opened(OpenOptions::new().read(true), libc::O_EXCL, device).map(drop)
    }

    fn device(&self, disk: &File) -> io::Result<String> {
        linux::device(disk)
    }

    fn read_from(&self, disk: &File, from: Source) -> io::Result<()> {
        linux::read_from(disk, from)
    }

    fn new_partitions(&self, disk: &File) -> io::Result<()> {
        linux::new_partitions(disk)
    }

    fn end_array(&self, state: &Path) -> io::Result<()> {
        fs::write(state, "clear")
    }

    fn end_volume(&self, name: &str) -> io::Result<()> {
        linux::end_volume(name)
    }

    fn end_swap(&self, device: &Path) -> io::Result<()> {
        linux::end_swap(device)
    }

    fn wait(&self) {
        std::thread::sleep(Duration::from_millis(250));
    }

    fn restart(&self) -> Result<(), RestartNo> {
        let words = ["--no-block", "reboot"];
        let asked = match system_program("systemctl", words, Duration::from_secs(60)) {
            Read::Known(run) => run.run().is_ok_and(|ran| ran.went_well()),
            Read::NotThere | Read::NotKnown(_) => false,
        };
        // not every rescue system has systemd, and the kernel needs none
        if asked {
            Ok(())
        } else {
            linux::restart().map_err(|_| RestartNo::NotStarted)
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "system_test.rs"]
mod system_test;
