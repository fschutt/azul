//! A folder of the machine as a sandbox sees it: it can be read, and nothing in it can be changed.
//!
//! The engine has a read-only mount of its own, and it is not enough: it refuses a change by the name of a file, but a file that is open is
//! given out as it is, and the engine deletes, cuts and touches an open file through that file. A function could delete its own source that
//! way, and with it the one of every call after it (found by `engine_nothing_of_a_call_is_there_for_the_next_one`). Here an open file refuses
//! too.

use std::{
    io,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use tokio::io::{AsyncRead, AsyncSeek, AsyncWrite, ReadBuf};
use virtual_fs::{FileOpener, FileSystem, FsError, ListedEntry, Metadata, OpenOptions, OpenOptionsConfig, ReadDir, VirtualFile};

type Inner = Arc<dyn FileSystem + Send + Sync + 'static>;
type InnerFile = Box<dyn VirtualFile + Send + Sync + 'static>;

/// A file system that can only be read, down to its open files.
#[derive(Debug)]
pub struct ReadOnly(Inner);

impl ReadOnly {
    #[must_use]
    pub fn new(inner: Inner) -> ReadOnly {
        ReadOnly(inner)
    }
}

fn no<T>() -> virtual_fs::Result<T> {
    Err(FsError::PermissionDenied)
}

impl FileSystem for ReadOnly {
    fn readlink(&self, path: &Path) -> virtual_fs::Result<PathBuf> {
        self.0.readlink(path)
    }

    fn read_dir(&self, path: &Path) -> virtual_fs::Result<ReadDir> {
        self.0.read_dir(path)
    }

    fn list_dir(&self, path: &Path) -> virtual_fs::Result<Vec<ListedEntry>> {
        self.0.list_dir(path)
    }

    fn check_list_dir(&self, path: &Path) -> virtual_fs::Result<()> {
        self.0.check_list_dir(path)
    }

    fn create_dir(&self, _path: &Path) -> virtual_fs::Result<()> {
        no()
    }

    fn create_symlink(&self, _source: &Path, _target: &Path) -> virtual_fs::Result<()> {
        no()
    }

    fn hard_link(&self, _source: &Path, _target: &Path) -> virtual_fs::Result<()> {
        no()
    }

    fn remove_dir(&self, _path: &Path) -> virtual_fs::Result<()> {
        no()
    }

    fn rename<'a>(&'a self, _from: &'a Path, _to: &'a Path) -> Pin<Box<dyn std::future::Future<Output = virtual_fs::Result<()>> + Send + 'a>> {
        Box::pin(async { no() })
    }

    fn metadata(&self, path: &Path) -> virtual_fs::Result<Metadata> {
        self.0.metadata(path)
    }

    fn symlink_metadata(&self, path: &Path) -> virtual_fs::Result<Metadata> {
        self.0.symlink_metadata(path)
    }

    fn remove_file(&self, _path: &Path) -> virtual_fs::Result<()> {
        no()
    }

    fn new_open_options(&self) -> OpenOptions<'_> {
        OpenOptions::new(self)
    }
}

impl FileOpener for ReadOnly {
    fn open(&self, path: &Path, conf: &OpenOptionsConfig) -> virtual_fs::Result<InnerFile> {
        if conf.write || conf.append || conf.truncate || conf.create || conf.create_new {
            return no();
        }
        self.0.new_open_options().options(conf.clone()).open(path).map(|file| Box::new(OnlyRead(file)) as InnerFile)
    }
}

/// An open file that can only be read.
#[derive(Debug)]
struct OnlyRead(InnerFile);

impl VirtualFile for OnlyRead {
    fn last_accessed(&self) -> u64 {
        self.0.last_accessed()
    }

    fn last_modified(&self) -> u64 {
        self.0.last_modified()
    }

    fn created_time(&self) -> u64 {
        self.0.created_time()
    }

    fn set_times(&mut self, _atime: Option<u64>, _mtime: Option<u64>) -> virtual_fs::Result<()> {
        no()
    }

    fn size(&self) -> u64 {
        self.0.size()
    }

    fn set_len(&mut self, _new_size: u64) -> virtual_fs::Result<()> {
        no()
    }

    fn set_mode(&mut self, _mode: u32) -> virtual_fs::Result<()> {
        no()
    }

    fn unlink(&mut self) -> virtual_fs::Result<()> {
        no()
    }

    fn is_open(&self) -> bool {
        self.0.is_open()
    }

    fn poll_read_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<usize>> {
        Pin::new(&mut *self.0).poll_read_ready(cx)
    }

    fn poll_write_ready(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<usize>> {
        Poll::Ready(Err(io::ErrorKind::PermissionDenied.into()))
    }
}

impl AsyncRead for OnlyRead {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buffer: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.0).poll_read(cx, buffer)
    }
}

impl AsyncSeek for OnlyRead {
    fn start_seek(mut self: Pin<&mut Self>, position: io::SeekFrom) -> io::Result<()> {
        Pin::new(&mut *self.0).start_seek(position)
    }

    fn poll_complete(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<u64>> {
        Pin::new(&mut *self.0).poll_complete(cx)
    }
}

impl AsyncWrite for OnlyRead {
    fn poll_write(self: Pin<&mut Self>, _cx: &mut Context<'_>, _buffer: &[u8]) -> Poll<io::Result<usize>> {
        Poll::Ready(Err(io::ErrorKind::PermissionDenied.into()))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
#[path = "readonly_test.rs"]
mod tests;
