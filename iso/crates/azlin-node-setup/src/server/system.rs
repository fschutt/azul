//! What this program asks of the kernel and of systemd. A test brings a system of its own, and its disks are files.

#![allow(unsafe_code)]

use std::{
    fs::{self, File, OpenOptions},
    io,
    path::Path,
    time::Duration,
};

use azlin_known::Read;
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

pub trait System {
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
        io,
        os::{
            fd::AsRawFd as _,
            unix::fs::{FileTypeExt as _, MetadataExt as _},
        },
    };

    use super::{File, Source};

    /// `BLKRRPART` of `linux/fs.h`.
    const READ_THE_TABLE_AGAIN: u32 = 0x125f;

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

    pub fn new_partitions(disk: &File) -> io::Result<()> {
        // SAFETY: the call takes an open file and no pointer. On a file that is no disk it is an error.
        match unsafe { libc::ioctl(disk.as_raw_fd(), READ_THE_TABLE_AGAIN as _) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

/// Only Linux gives a disk in this way. The program compiles on a Mac for its tests, whose disks are files.
#[cfg(not(target_os = "linux"))]
mod linux {
    use std::io;

    use super::{File, Source};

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

    fn restart(&self) -> Result<(), RestartNo> {
        let run = match system_program(
            "systemctl",
            ["--no-block", "reboot"],
            Duration::from_secs(60),
        ) {
            Read::Known(run) => run,
            Read::NotThere | Read::NotKnown(_) => return Err(RestartNo::NotStarted),
        };
        match run.run() {
            Ok(ran) if ran.went_well() => Ok(()),
            Ok(_) | Err(_) => Err(RestartNo::NotStarted),
        }
    }
}
