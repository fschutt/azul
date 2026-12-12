//! What grit takes from `std::os::unix` and WASIX does not have. WASIX has no file modes,
//! owners or chmod: a file is not executable and belongs to nobody. Everything else comes from
//! the WASI standard library. On other systems this module hands out the real `std::os::unix`.

#[cfg(not(target_os = "wasi"))]
pub use std::os::unix::fs::{symlink, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};

/// `std::fs::set_permissions`. WASIX cannot change permissions, so there is nothing to do.
#[cfg(not(target_os = "wasi"))]
pub fn set_permissions<P: AsRef<std::path::Path>>(
    path: P,
    perm: std::fs::Permissions,
) -> std::io::Result<()> {
    std::fs::set_permissions(path, perm)
}

#[cfg(target_os = "wasi")]
pub use self::wasi::*;

#[cfg(target_os = "wasi")]
mod wasi {
    use std::fs::{FileType, Metadata, OpenOptions, Permissions};
    use std::io;
    use std::os::wasi::fs::MetadataExt as WasiMetadataExt;
    use std::path::Path;

    pub fn symlink<P: AsRef<Path>, Q: AsRef<Path>>(original: P, link: Q) -> io::Result<()> {
        std::os::wasi::fs::symlink_path(original, link)
    }

    pub fn set_permissions<P: AsRef<Path>>(path: P, perm: Permissions) -> io::Result<()> {
        match std::fs::set_permissions(path, perm) {
            Err(e) if e.kind() == io::ErrorKind::Unsupported => Ok(()),
            other => other,
        }
    }

    pub trait PermissionsExt {
        fn mode(&self) -> u32;
        fn set_mode(&mut self, mode: u32);
        fn from_mode(mode: u32) -> Self;
    }

    impl PermissionsExt for Permissions {
        fn mode(&self) -> u32 {
            if self.readonly() {
                0o444
            } else {
                0o644
            }
        }

        fn set_mode(&mut self, mode: u32) {
            self.set_readonly(mode & 0o222 == 0);
        }

        fn from_mode(mode: u32) -> Self {
            // a Permissions can only come from a file; the folder of the program is always there
            let mut perm = std::fs::metadata("/")
                .or_else(|_| std::fs::metadata("."))
                .map(|m| m.permissions())
                .unwrap_or_else(|e| panic!("no permissions to start from: {e}"));
            perm.set_readonly(mode & 0o222 == 0);
            perm
        }
    }

    pub trait OpenOptionsExt {
        fn mode(&mut self, mode: u32) -> &mut Self;
        fn custom_flags(&mut self, flags: i32) -> &mut Self;
    }

    impl OpenOptionsExt for OpenOptions {
        fn mode(&mut self, _mode: u32) -> &mut Self {
            self
        }

        fn custom_flags(&mut self, _flags: i32) -> &mut Self {
            self
        }
    }

    pub trait FileTypeExt {
        fn is_block_device(&self) -> bool;
        fn is_char_device(&self) -> bool;
        fn is_fifo(&self) -> bool;
        fn is_socket(&self) -> bool;
    }

    impl FileTypeExt for FileType {
        fn is_block_device(&self) -> bool {
            false
        }

        fn is_char_device(&self) -> bool {
            false
        }

        fn is_fifo(&self) -> bool {
            false
        }

        fn is_socket(&self) -> bool {
            false
        }
    }

    /// The file type bits and the permission bits of a file, as far as WASIX knows them.
    pub trait MetadataExt {
        fn mode(&self) -> u32;
        fn uid(&self) -> u32;
        fn gid(&self) -> u32;
        fn ino(&self) -> u64;
        fn dev(&self) -> u64;
        fn nlink(&self) -> u64;
        fn size(&self) -> u64;
        fn mtime(&self) -> i64;
        fn mtime_nsec(&self) -> i64;
        fn ctime(&self) -> i64;
        fn ctime_nsec(&self) -> i64;
        fn atime(&self) -> i64;
        fn atime_nsec(&self) -> i64;
    }

    impl MetadataExt for Metadata {
        fn mode(&self) -> u32 {
            let kind = self.file_type();
            let bits = if kind.is_dir() {
                0o040_000 | 0o755
            } else if kind.is_symlink() {
                0o120_000 | 0o777
            } else {
                0o100_000 | if self.permissions().readonly() { 0o444 } else { 0o644 }
            };
            bits
        }

        fn uid(&self) -> u32 {
            0
        }

        fn gid(&self) -> u32 {
            0
        }

        fn ino(&self) -> u64 {
            WasiMetadataExt::ino(self)
        }

        fn dev(&self) -> u64 {
            WasiMetadataExt::dev(self)
        }

        fn nlink(&self) -> u64 {
            WasiMetadataExt::nlink(self)
        }

        fn size(&self) -> u64 {
            WasiMetadataExt::size(self)
        }

        fn mtime(&self) -> i64 {
            (WasiMetadataExt::mtim(self) / 1_000_000_000) as i64
        }

        fn mtime_nsec(&self) -> i64 {
            (WasiMetadataExt::mtim(self) % 1_000_000_000) as i64
        }

        fn ctime(&self) -> i64 {
            (WasiMetadataExt::ctim(self) / 1_000_000_000) as i64
        }

        fn ctime_nsec(&self) -> i64 {
            (WasiMetadataExt::ctim(self) % 1_000_000_000) as i64
        }

        fn atime(&self) -> i64 {
            (WasiMetadataExt::atim(self) / 1_000_000_000) as i64
        }

        fn atime_nsec(&self) -> i64 {
            (WasiMetadataExt::atim(self) % 1_000_000_000) as i64
        }
    }
}
