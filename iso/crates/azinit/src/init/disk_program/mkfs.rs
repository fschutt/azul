//! `azinit format DISK LABEL`: becomes the image's `mkfs.xfs`, for one disk.
//!
//! `mkfs.xfs` looks at a disk before it writes: whether something is on it already. It is a large program in C that reads a stranger's bytes, and it must write to
//! a whole disk. So before it starts, this process gives up everything else: the rights of root except the one that the kernel asks for to set the size of the
//! blocks, all files that `mkfs.xfs` does not need, all ports, and the system calls that no build program has. These locks stay when a process becomes another
//! program. The list of `libs/syscalls` for the programs of the node cannot be closed here, because it takes away the right to start a program; these are the one
//! for the jobs of azci (`Who::Job`) and over it the one for a process that stays alone (`install_alone`). With a second process, `mkfs.xfs` could end, init would give
//! the disk to the store, and the second one would still write to it.
//!
//! It is no longer root, because root may change the owner and the mode of every file, and Landlock does not look at that. The user [`USER`] owns one thing:
//! the node of this disk in `/dev`. It gets it here, and init takes it back when the format has ended ([`take_back`]).
//!
//! The process keeps its number, so for init it is `mkfs.xfs` from the start: init ends it after its time limit and hears of its end.

use std::{
    convert::Infallible,
    ffi::CString,
    fs::Permissions,
    io,
    os::unix::{
        ffi::OsStrExt as _,
        fs::{lchown, PermissionsExt as _},
    },
    path::Path,
    process::Command,
};

use azlin_proto::node_toml::labels::{DataLabel, DiskName};
use azlin_syscalls::{
    linux,
    reach::{self, reads_if_there, runs, uses, Connects, Reach, Sends, Tcp, Udp, WITH_UDP},
    Who,
};
use rustix::thread::CapabilitySet;

use super::KeptBy;
use crate::{
    contract::{exit::Fault, roles},
    init::format::{mkfs_args_in, MKFS},
    initwarn,
    util::sys_raw,
};

/// The user of `mkfs.xfs`. Of all files, it owns the node of the disk that it formats, and only until it has ended.
pub const USER: u32 = 1008;
/// Who may open a disk when no format runs: root.
const NODE_MODE: u32 = 0o600;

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
    close(program, &dev.join(disk.as_str()), wanted)?;
    let error = sys_raw::execv(&path, &words);
    Err(anyhow::anyhow!("{}: {error}", program.display()))
}

/// Closes the locks around `program` and the disk with the node `disk`.
///
/// # Errors
/// [`Fault::Locks`]: one of them does not close.
pub fn close(program: &Path, disk: &Path, wanted: u32) -> anyhow::Result<()> {
    let open = |what: &'static str| move |e: io::Error| Fault::locks(format!("{what}: {e}"));
    super::goes_first().map_err(open("its place when memory runs out"))?;
    if rustix::process::geteuid().is_root() {
        lchown(disk, Some(USER), Some(USER)).map_err(open("the node of the disk"))?;
    }
    super::leave_root(USER, CapabilitySet::SYS_ADMIN, KeptBy::TheNextOneToo)
        .map_err(open("the rights of root"))?;
    reach::close(&one_disk(program, disk), wanted).map_err(Fault::locks)?;
    linux::install(Who::Job { bound: false })
        .map_err(|e| Fault::locks(format!("the filter of system calls: {e}")))?;
    linux::install_alone()
        .map_err(|e| Fault::locks(format!("the filter for a process that stays alone: {e}")))?;
    Ok(())
}

/// Gives the node of `disk` back to root, whichever way its format ended. When init itself starts anew while a format runs, the node stays with [`USER`] until
/// the next start of the server. No other program has this user, and a second format reaches its own disk only.
pub(crate) fn take_back(disk: &str) {
    match back_to_root(&Path::new("/dev").join(disk)) {
        Ok(()) => {}
        // the disk was pulled out, and its node went with it
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => initwarn!("/dev/{disk} stays with the user of mkfs.xfs: {e}"),
    }
}

/// Makes root the owner of `node`, and the only one who may open it.
///
/// # Errors
/// The node is gone, or this process is not root.
pub fn back_to_root(node: &Path) -> io::Result<()> {
    // the owner first: until then the user could open the node to everybody again
    lchown(node, Some(0), Some(0))?;
    std::fs::set_permissions(node, Permissions::from_mode(NODE_MODE))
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
