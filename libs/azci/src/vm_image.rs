//! Writes a folder into a file that a virtual machine mounts read-only: EROFS, uncompressed.
//!
//! Only azci writes such an image and only the kernel inside of a machine reads one, so nothing here takes the words of a job for the shape of a file
//! system. The format: https://docs.kernel.org/filesystems/erofs.html and `fs/erofs/erofs_fs.h`. A block has 4096 bytes. Block 0 holds the head of the
//! image, then come the inodes (the long form, 64 bytes each), then what is in the folders and the files, each from a block of its own on.
//!
//! All files belong to the user of the box ([`OWNER`]). Of the extended attributes only the mark of an overlay is kept that hides a folder of a lower
//! layer; a layer hides a file with a device 0/0, which is kept as one.

use std::{
    collections::HashMap,
    ffi::OsStr,
    fs,
    io::{self, BufWriter, Read, Write},
    os::unix::{ffi::OsStrExt, fs::{FileTypeExt, MetadataExt}},
    path::{Path, PathBuf},
};

/// The user in the machine that the box belongs to.
pub const OWNER: u32 = 1000;
const BLOCK: u64 = 4096;
const MAGIC: u32 = 0xE0F5_E1E2;
/// An inode has this place, or a second one when it says that it hides what lies below.
const PLACE: u64 = 64;
/// The number of an inode counts places of 32 bytes.
const NUMBER: u64 = 32;
/// `trusted.overlay.opaque` for a user who is not root.
const OPAQUE: &str = "user.overlay.opaque";
const MOST_FILES: usize = 8_000_000;

enum What {
    Folder(Vec<(Vec<u8>, usize)>),
    File(PathBuf),
    Link(Vec<u8>),
    /// A device 0/0: what an overlay writes for a file that is gone.
    Gone,
}

struct Node {
    what: What,
    mode: u32,
    size: u64,
    seconds: i64,
    nanos: u32,
    names: u32,
    parent: usize,
    hides: bool,
    /// Where its inode is, in bytes from the first one.
    place: u64,
    /// Its first block.
    block: u32,
}

impl Node {
    fn kind(&self) -> u8 {
        match self.what {
            What::File(_) => 1,
            What::Folder(_) => 2,
            What::Gone => 3,
            What::Link(_) => 7,
        }
    }

    fn number(&self) -> u64 {
        self.place / NUMBER
    }
}

/// Writes all that is below `folder` into the new file `to`.
pub fn write(folder: &Path, to: &Path) -> io::Result<()> {
    let mut nodes = collected(folder)?;
    // the inodes, one after the other; the root is the first
    let mut place = PLACE;
    for node in &mut nodes {
        // an inode with its attribute does not go over the end of a block
        let takes = if node.hides { PLACE * 2 } else { PLACE };
        if place % BLOCK + takes > BLOCK {
            place = place.next_multiple_of(BLOCK);
        }
        node.place = place;
        place += takes;
    }
    let mut block = 1 + place.div_ceil(BLOCK);
    let folders: Vec<Option<Vec<u8>>> = (0..nodes.len()).map(|at| listed(&nodes, at)).collect::<io::Result<_>>()?;
    for (node, list) in nodes.iter_mut().zip(&folders) {
        if let Some(list) = list {
            node.size = list.len() as u64;
        }
        if node.size > 0 {
            node.block = u32::try_from(block).map_err(|_| io::Error::other("the image is over 16 TB"))?;
            block += node.size.div_ceil(BLOCK);
        }
    }
    let blocks = u32::try_from(block).map_err(|_| io::Error::other("the image is over 16 TB"))?;
    let file = fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    let mut out = Counted { to: BufWriter::with_capacity(1 << 20, file), at: 0 };
    out.fill(1024)?;
    out.put(&head(&nodes, blocks))?;
    out.fill(BLOCK)?;
    for node in &nodes {
        out.fill(BLOCK + node.place)?;
        out.put(&inode(node, u32::try_from(node.number()).unwrap_or(u32::MAX)))?;
    }
    for (node, list) in nodes.iter().zip(&folders) {
        if node.size == 0 {
            continue;
        }
        out.fill(u64::from(node.block) * BLOCK)?;
        match (&node.what, list) {
            (What::Folder(_), Some(list)) => out.put(list)?,
            (What::Link(to), _) => out.put(to)?,
            (What::File(path), _) => {
                // one that shrinks or grows now has the length that its inode says, and the next look at its times finds it changed
                let mut from = opened(path)?.take(node.size);
                out.at += io::copy(&mut from, &mut out.to)?;
            }
            (What::Folder(_) | What::Gone, _) => {}
        }
        out.fill(u64::from(node.block) * BLOCK + node.size)?;
    }
    out.fill(u64::from(blocks) * BLOCK)?;
    out.to.flush()?;
    Ok(())
}

fn opened(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

struct Counted<W: Write> {
    to: BufWriter<W>,
    at: u64,
}

impl<W: Write> Counted<W> {
    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.at += bytes.len() as u64;
        self.to.write_all(bytes)
    }

    /// Zeros up to `until`.
    fn fill(&mut self, until: u64) -> io::Result<()> {
        let missing = until.checked_sub(self.at).ok_or_else(|| io::Error::other("the parts of the image overlap"))?;
        io::copy(&mut io::repeat(0).take(missing), &mut self.to)?;
        self.at = until;
        Ok(())
    }
}

/// All files below `folder`, each folder before what is in it. A file with several names is there once.
fn collected(folder: &Path) -> io::Result<Vec<Node>> {
    let root = fs::symlink_metadata(folder)?;
    let mut nodes = vec![node(folder, &root, What::Folder(Vec::new()), 0)?];
    let mut known: HashMap<(u64, u64), usize> = HashMap::new();
    let mut todo = vec![(0usize, folder.to_path_buf())];
    while let Some((parent, at)) = todo.pop() {
        let mut inside = Vec::new();
        let entries = fs::read_dir(&at).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", at.display())))?;
        for entry in entries {
            let entry = entry?;
            let (path, meta) = (entry.path(), entry.metadata()?);
            let name = entry.file_name().as_bytes().to_vec();
            if let Some(there) = known.get(&(meta.dev(), meta.ino())) {
                nodes[*there].names += 1;
                inside.push((name, *there));
                continue;
            }
            let kind = meta.file_type();
            let what = if kind.is_dir() {
                What::Folder(Vec::new())
            } else if kind.is_file() {
                What::File(path.clone())
            } else if kind.is_symlink() {
                What::Link(fs::read_link(&path)?.as_os_str().as_bytes().to_vec())
            } else if kind.is_char_device() && meta.rdev() == 0 {
                What::Gone
            } else {
                // a socket, a pipe or a device of a machine is none in another one
                continue;
            };
            let at = nodes.len();
            if at >= MOST_FILES {
                return Err(io::Error::other(format!("{}: too many files for an image", folder.display())));
            }
            if kind.is_dir() {
                todo.push((at, path.clone()));
            } else if meta.nlink() > 1 {
                known.insert((meta.dev(), meta.ino()), at);
            }
            nodes.push(node(&path, &meta, what, parent)?);
            inside.push((name, at));
        }
        nodes[parent].names = 2 + inside.iter().filter(|(_, at)| matches!(nodes[*at].what, What::Folder(_))).count() as u32;
        nodes[parent].what = What::Folder(inside);
    }
    Ok(nodes)
}

fn node(path: &Path, meta: &fs::Metadata, what: What, parent: usize) -> io::Result<Node> {
    let size = match &what {
        What::File(_) => meta.len(),
        What::Link(to) => to.len() as u64,
        What::Folder(_) | What::Gone => 0,
    };
    let hides = matches!(what, What::Folder(_)) && attribute(path, OPAQUE)?;
    // no program of another machine gets the rights of its owner
    let mode = meta.mode() & !0o6000;
    Ok(Node { what, mode, size, seconds: meta.mtime(), nanos: meta.mtime_nsec() as u32, names: 1, parent, hides, place: 0, block: 0 })
}

/// Whether the folder has the attribute with the value `y`.
#[cfg(target_os = "linux")]
fn attribute(path: &Path, name: &str) -> io::Result<bool> {
    let words = |text: &OsStr| std::ffi::CString::new(text.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput));
    let (path, name) = (words(path.as_os_str())?, words(OsStr::new(name))?);
    let mut value = [0u8; 8];
    // SAFETY: both texts end with a zero and live until the call returns, and the buffer has the length that is given.
    let read = unsafe { libc::lgetxattr(path.as_ptr(), name.as_ptr(), value.as_mut_ptr().cast(), value.len()) };
    Ok(read == 1 && value[0] == b'y')
}

#[cfg(not(target_os = "linux"))]
fn attribute(_: &Path, _: &str) -> io::Result<bool> {
    Ok(false)
}

/// What stands in the blocks of a folder: in each block first the entries (number, where the name begins, kind) and then their names, all in the order of
/// the bytes of the names. `None` for what is no folder.
fn listed(nodes: &[Node], at: usize) -> io::Result<Option<Vec<u8>>> {
    const ENTRY: usize = 12;
    let What::Folder(inside) = &nodes[at].what else { return Ok(None) };
    let mut names: Vec<(&[u8], usize)> = inside.iter().map(|(name, node)| (name.as_slice(), *node)).collect();
    names.extend([(b".".as_slice(), at), (b"..".as_slice(), nodes[at].parent)]);
    names.sort_unstable();
    let mut out: Vec<u8> = Vec::new();
    let mut rest = names.as_slice();
    while !rest.is_empty() {
        let mut takes = 0;
        let count = rest.iter().take_while(|(name, _)| { takes += ENTRY + name.len(); takes <= BLOCK as usize }).count();
        if count == 0 {
            return Err(io::Error::other("a name is too long for an image"));
        }
        let (now, later) = rest.split_at(count);
        // the blocks before this one are full
        out.resize(out.len().next_multiple_of(BLOCK as usize), 0);
        let mut begins = count * ENTRY;
        for (name, node) in now {
            out.extend(nodes[*node].number().to_le_bytes());
            out.extend((begins as u16).to_le_bytes());
            out.extend([nodes[*node].kind(), 0]);
            begins += name.len();
        }
        now.iter().for_each(|(name, _)| out.extend(*name));
        rest = later;
    }
    Ok(Some(out))
}

fn head(nodes: &[Node], blocks: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    out.extend(MAGIC.to_le_bytes());
    out.extend([0; 8]); // no sum of the head, no features that an older kernel may pass over
    out.extend([12, 0]); // 4096 bytes a block
    out.extend((nodes[0].number() as u16).to_le_bytes());
    out.extend((nodes.len() as u64).to_le_bytes());
    out.extend([0; 12]); // the time of the image
    out.extend(blocks.to_le_bytes());
    out.extend(1u32.to_le_bytes()); // the block of the first inode
    out.resize(128, 0);
    out
}

fn inode(node: &Node, number: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(PLACE as usize * 2);
    out.extend(1u16.to_le_bytes()); // the long form, its bytes in blocks one after the other
    out.extend((if node.hides { 6u16 } else { 0 }).to_le_bytes());
    out.extend((node.mode as u16).to_le_bytes());
    out.extend([0; 2]);
    out.extend(node.size.to_le_bytes());
    out.extend(node.block.to_le_bytes());
    out.extend(number.to_le_bytes());
    out.extend(OWNER.to_le_bytes());
    out.extend(OWNER.to_le_bytes());
    out.extend(node.seconds.to_le_bytes());
    out.extend(node.nanos.to_le_bytes());
    out.extend(node.names.to_le_bytes());
    out.resize(PLACE as usize, 0);
    if node.hides {
        // a head of 12 bytes, then one attribute: the length of its name, 1 for `user.`, the length of its value
        out.extend([0; 12]);
        out.extend([14, 1, 1, 0]);
        out.extend(b"overlay.opaquey");
        out.push(0);
    }
    out
}

#[cfg(test)]
#[path = "vm_image_test.rs"]
mod tests;
