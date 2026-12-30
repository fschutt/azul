//! `azinit format DISK LABEL`: becomes the image's `mkfs.xfs`, for one disk.
//!
//! `mkfs.xfs` looks at a disk before it writes: whether something is on it already. It is a large program in C that reads a stranger's bytes, and it must write to
//! a whole disk. So before it starts, this process gives up everything else: the rights of root except the one that the kernel asks for to set the size of the
//! blocks, all files that `mkfs.xfs` does not need, all ports, and the system calls that no build program has. These locks stay when a process becomes another
//! program. The list of `libs/syscalls` for the programs of the node cannot be closed here, because it takes away the right to start a program; this is the one
//! for the jobs of azci (`Who::Job`).
//!
//! The process keeps its number, so for init it is `mkfs.xfs` from the start: init ends it after its time limit and hears of its end.

use std::{
    convert::Infallible, ffi::CString, os::unix::ffi::OsStrExt as _, path::Path, process::Command,
};

use azlin_proto::node_toml::labels::{DataLabel, DiskName};
use azlin_syscalls::{
    linux,
    reach::{self, reads_if_there, runs, uses, Connects, Reach, Sends, Tcp, Udp, WITH_UDP},
    Who,
};
use rustix::thread::CapabilitySet;

use crate::{
    contract::{exit::Fault, roles},
    init::format::{mkfs_args_in, MKFS},
    util::sys_raw,
};

/// The start of this role for init. It gets no handle and no word of init's surroundings.
pub(crate) fn command(disk: &str, label: &str) -> Command {
    let mut command = Command::new(super::this_program());
    command.args([roles::FORMAT, disk, label]).env_clear();
    command
}

/// The role `format`. It comes back only when `mkfs.xfs` did not start.
pub fn main(words: &[String]) -> i32 {
    let error = match named(words) {
        Ok((disk, label)) => {
            match become_mkfs(Path::new(MKFS), Path::new("/dev"), &disk, &label, WITH_UDP) {
                Ok(never) => match never {},
                Err(error) => error,
            }
        }
        Err(error) => error,
    };
    crate::contract::exit::finish(Err(error))
}

/// The disk and the label. Both are checked here once more, though init made them: with another word, this process would open another file.
fn named(words: &[String]) -> anyhow::Result<(DiskName, DataLabel)> {
    match words {
        [disk, label] => DiskName::parse(disk).zip(DataLabel::parse(label)),
        _ => None,
    }
    .ok_or_else(|| {
        anyhow::anyhow!(
            "azinit {} takes the name of a whole disk and the label of a data disk",
            roles::FORMAT
        )
    })
}

/// Closes the locks and becomes `program`, which makes the file system on `disk` in the folder `dev`. `wanted`: the smallest version of Landlock that will do.
///
/// # Errors
/// [`Fault::Locks`]: a lock does not close. Another error: the program does not start, for example because the image has none.
pub fn become_mkfs(
    program: &Path,
    dev: &Path,
    disk: &DiskName,
    label: &DataLabel,
    wanted: u32,
) -> anyhow::Result<Infallible> {
    let text = |bytes: &[u8]| CString::new(bytes);
    let path = text(program.as_os_str().as_bytes())?;
    let mut words = vec![path.clone()];
    for word in mkfs_args_in(dev, disk.as_str(), label.as_str()) {
        words.push(text(word.as_bytes())?);
    }
    super::keep_only(CapabilitySet::SYS_ADMIN)
        .map_err(|e| Fault::locks(format!("the rights of root: {e}")))?;
    let reach = one_disk(program, &dev.join(disk.as_str()));
    reach::close(&reach, wanted).map_err(Fault::locks)?;
    linux::install(Who::Job { bound: false })
        .map_err(|e| Fault::locks(format!("the filter of system calls: {e}")))?;
    let error = sys_raw::execv(&path, &words);
    Err(anyhow::anyhow!("{}: {error}", program.display()))
}

/// What `mkfs.xfs` reaches: itself, the disk, and what the kernel says of disks and mounts.
fn one_disk(program: &Path, disk: &Path) -> Reach {
    Reach {
        places: vec![
            runs(program),
            uses(disk),
            // whether the disk is mounted
            reads_if_there("/proc/self"),
            // the size of its sectors, and of the stripes of a RAID
            reads_if_there("/sys/dev/block"),
            reads_if_there("/sys/block"),
            reads_if_there("/sys/devices"),
            // the number of the new file system
            reads_if_there("/dev/urandom"),
        ],
        tcp: Tcp {
            listens: vec![],
            connects: Connects::To(vec![]),
        },
        udp: Udp {
            listens: vec![],
            sends: Sends::To(vec![]),
        },
    }
}

#[cfg(test)]
#[path = "mkfs_test.rs"]
mod tests;
