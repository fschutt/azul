//! C ABI handle wrapper (`Zip`) around `azul_layout::zip::ZipFile`.
//!
//! Exposes primitive operations (paths and byte buffers) so C, Python, and Lua bindings can build
//! and inspect archives without constructing `Vec<ZipFileEntry>`. The ABI surface is always
//! compiled; without the `zip` feature, entries still accumulate in memory while compression,
//! serialization, and parsing degrade to empty results. An archive that cannot be read is a handle
//! without an archive, never an empty archive.

use core::ffi::c_void;

use azul_css::{AzString, U8Vec};
use azul_layout::zip::ZipFile;

/// Logs a one-time warning when compression or parsing is invoked without the `zip` feature,
/// since returning an empty buffer otherwise looks identical to an empty archive.
#[cfg(not(feature = "zip"))]
fn announce_zip_stub(what: &str) {
    static ANNOUNCE: std::sync::Once = std::sync::Once::new();
    ANNOUNCE.call_once(|| {
        eprintln!(
            "[azul][zip] {what} called, but this build has no `zip` feature - the archive cannot \
             be compressed or parsed, so every result is EMPTY. Rebuild with: cargo build -p \
             azul-dll --features build-dll,zip"
        );
    });
}

/// In-memory ZIP archive builder owning a boxed `ZipFile`, freed once via `run_destructor`
/// using the standard handle convention.
#[repr(C)]
#[derive(Debug)]
pub struct Zip {
    /// Opaque pointer to the underlying `Zip` state.
    pub ptr: *mut c_void,
    /// Whether dropping this handle destroys the owned allocation (managed internally across copies and FFI calls).
    pub run_destructor: bool,
}

impl Clone for Zip {
    /// Deep copy - an archive is data, not a connection. A shallow copy would
    /// leave one of the two handles dangling the moment the other is deleted.
    fn clone(&self) -> Self {
        self.archive().cloned().map_or_else(Self::none, Self::from_archive)
    }
}

impl Default for Zip {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Zip {
    fn drop(&mut self) {
        if self.run_destructor && !self.ptr.is_null() {
            drop(unsafe { Box::from_raw(self.ptr.cast::<ZipFile>()) });
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

impl Zip {
    fn from_archive(archive: ZipFile) -> Self {
        Self {
            ptr: Box::into_raw(Box::new(archive)).cast::<c_void>(),
            run_destructor: true,
        }
    }

    /// No archive. An empty one in its place would look like what was read, and `to_file` would write
    /// it over the file that could not be read.
    const fn none() -> Self {
        Self {
            ptr: core::ptr::null_mut(),
            run_destructor: false,
        }
    }

    /// The archive, or none for one that cannot be read: the reason goes to the log.
    #[cfg(feature = "zip")]
    fn from_result(read: Result<ZipFile, azul_layout::zip::ZipReadError>) -> Self {
        match read {
            Ok(archive) => Self::from_archive(archive),
            Err(why) => {
                eprintln!("[azul] Zip: the archive is not opened: {why}");
                Self::none()
            }
        }
    }

    fn archive(&self) -> Option<&ZipFile> {
        unsafe { self.ptr.cast::<ZipFile>().as_ref() }
    }

    fn archive_mut(&mut self) -> Option<&mut ZipFile> {
        unsafe { self.ptr.cast::<ZipFile>().as_mut() }
    }

    /// An empty archive.
    ///
    /// # Returns
    ///
    /// A newly constructed `Zip` instance ready for configuration or use.
    #[must_use]
    pub fn new() -> Self {
        Self::from_archive(ZipFile::new())
    }

    /// Parses a ZIP archive from `bytes`, refusing one with a path that leaves the folder it is unpacked into (`..`, an absolute path, a drive). Returns a handle without an archive (`is_valid` is false) for one that is refused or malformed, and without the `zip` feature: it takes no files and `to_file` writes nothing, so what could not be read is never replaced by an empty archive.
    ///
    /// An archive that unpacks to more than 1 GiB in one entry, to more than 2 GiB in all (a quarter of both on a 32-bit system), or has more than 100,000 entries is refused; `from_bytes_with_limits` asks for other limits.
    ///
    /// # Arguments
    ///
    /// * `bytes` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// A new `Zip` instance initialized via `from_bytes` (for example `Zip::from_bytes(...)`).
    #[must_use]
    pub fn from_bytes(bytes: U8Vec) -> Self {
        #[cfg(feature = "zip")]
        {
            Self::from_result(ZipFile::from_bytes(
                bytes.as_ref(),
                &azul_layout::zip::ZipReadConfig::default(),
            ))
        }
        #[cfg(not(feature = "zip"))]
        {
            let _ = bytes;
            announce_zip_stub("Zip::from_bytes");
            Self::none()
        }
    }

    /// Parses a ZIP archive as `from_bytes` does, with limits of the program's own: an archive that goes over one of them is refused (`is_valid` is false). `0` is no limit.
    ///
    /// # Arguments
    ///
    /// * `bytes` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    /// * `max_file_size` - The most bytes one entry unpacks to (for example `4_294_967_296`).
    /// * `max_total_size` - The most bytes all entries together unpack to (for example `8_589_934_592`).
    /// * `max_entries` - The most entries the archive has (for example `100_000`).
    ///
    /// # Returns
    ///
    /// A new `Zip` instance initialized via `from_bytes_with_limits` (for example `Zip::from_bytes_with_limits(...)`).
    #[must_use]
    pub fn from_bytes_with_limits(
        bytes: U8Vec,
        max_file_size: u64,
        max_total_size: u64,
        max_entries: u64,
    ) -> Self {
        #[cfg(feature = "zip")]
        {
            let limits = azul_layout::zip::ZipReadConfig::default()
                .with_max_file_size(max_file_size)
                .with_max_total_size(max_total_size)
                .with_max_entries(max_entries);
            Self::from_result(ZipFile::from_bytes(bytes.as_ref(), &limits))
        }
        #[cfg(not(feature = "zip"))]
        {
            // drop: without the feature `zip` nothing is read.
            let _ = (bytes, max_file_size, max_total_size, max_entries);
            announce_zip_stub("Zip::from_bytes_with_limits");
            Self::none()
        }
    }

    /// Read and parse a `.zip` off disk, as `from_bytes` does. A file that is not there or cannot be read gives a handle without an archive (`is_valid` is false): a new archive starts with `create`.
    ///
    /// # Arguments
    ///
    /// * `path` - Filesystem or resource path string (for example `"./output/report.pdf"`).
    ///
    /// # Returns
    ///
    /// A new `Zip` instance initialized via `from_file` (for example `Zip::from_file(...)`).
    #[must_use]
    pub fn from_file(path: AzString) -> Self {
        #[cfg(feature = "zip")]
        {
            Self::from_result(ZipFile::from_file(
                std::path::Path::new(path.as_str()),
                &azul_layout::zip::ZipReadConfig::default(),
            ))
        }
        #[cfg(not(feature = "zip"))]
        {
            let _ = path;
            announce_zip_stub("Zip::from_file");
            Self::none()
        }
    }

    /// `true` if this handle owns an archive. False for an archive that could not be read,
    /// or a handle already deleted.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.ptr.is_null()
    }

    /// Appends a file entry at `path` (allows duplicate paths per the ZIP specification).
    ///
    /// # Arguments
    ///
    /// * `path` - Filesystem or resource path string (for example `"./output/report.pdf"`).
    /// * `data` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    pub fn add_file(&mut self, path: AzString, data: U8Vec) {
        if let Some(z) = self.archive_mut() {
            z.add_file(path.as_str().to_string(), data.as_ref().to_vec());
        }
    }

    /// Appends an explicit empty directory entry (optional; file paths may already include `/` separators).
    ///
    /// # Arguments
    ///
    /// * `path` - Filesystem or resource path string (for example `"./output/report.pdf"`).
    pub fn add_directory(&mut self, path: AzString) {
        if let Some(z) = self.archive_mut() {
            z.add_directory(path.as_str().to_string());
        }
    }

    /// Drop every entry with this exact path.
    ///
    /// # Arguments
    ///
    /// * `path` - Filesystem or resource path string (for example `"./output/report.pdf"`).
    pub fn remove(&mut self, path: AzString) {
        if let Some(z) = self.archive_mut() {
            z.remove(path.as_str());
        }
    }

    /// `true` if an entry with this exact path exists.
    ///
    /// # Arguments
    ///
    /// * `path` - Filesystem or resource path string (for example `"./output/report.pdf"`).
    ///
    /// # Returns
    ///
    /// `true` if `contains` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn contains(&self, path: AzString) -> bool {
        self.archive().is_some_and(|z| z.contains(path.as_str()))
    }

    /// Number of entries, files and directories alike.
    ///
    /// # Returns
    ///
    /// Computed `usize` result (for example `0` or `1`).
    #[must_use]
    pub fn file_count(&self) -> usize {
        self.archive().map_or(0, |z| z.entries.len())
    }

    /// Path of entry `index`; empty string when out of range.
    ///
    /// # Arguments
    ///
    /// * `index` - Zero-based item index (for example `0` for the first item).
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    #[must_use]
    pub fn file_path(&self, index: usize) -> AzString {
        self.archive()
            .and_then(|z| z.entries.get(index))
            .map_or_else(
                || AzString::from_const_str(""),
                |e| AzString::from(e.path.clone()),
            )
    }

    /// Contents of entry `index`; empty when out of range or a directory.
    ///
    /// # Arguments
    ///
    /// * `index` - Zero-based item index (for example `0` for the first item).
    ///
    /// # Returns
    ///
    /// Resulting `U8Vec` value from `Zip::file_data`.
    #[must_use]
    pub fn file_data(&self, index: usize) -> U8Vec {
        self.archive()
            .and_then(|z| z.entries.get(index))
            .map_or_else(
                || U8Vec::from_vec(Vec::new()),
                |e| U8Vec::from_vec(e.data.clone()),
            )
    }

    /// `true` if entry `index` is a directory record.
    ///
    /// # Arguments
    ///
    /// * `index` - Zero-based item index (for example `0` for the first item).
    ///
    /// # Returns
    ///
    /// `true` if `file_is_directory` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn file_is_directory(&self, index: usize) -> bool {
        self.archive()
            .and_then(|z| z.entries.get(index))
            .is_some_and(|e| e.is_directory)
    }

    /// Returns the bytes of the entry at `path`, or an empty vector if missing (use `contains` to distinguish missing entries from zero-byte files).
    ///
    /// # Arguments
    ///
    /// * `path` - Filesystem or resource path string (for example `"./output/report.pdf"`).
    ///
    /// # Returns
    ///
    /// The requested file as `U8Vec` (passed as `U8Vec`).
    #[must_use]
    pub fn get_file(&self, path: AzString) -> U8Vec {
        self.archive()
            .and_then(|z| z.get(path.as_str()))
            .map_or_else(
                || U8Vec::from_vec(Vec::new()),
                |e| U8Vec::from_vec(e.data.clone()),
            )
    }

    /// Compresses the archive into ZIP bytes using deflate level 6 (returns empty on failure or without the `zip` feature).
    ///
    /// # Returns
    ///
    /// Resulting `U8Vec` value from `Zip::to_bytes`.
    #[must_use]
    pub fn to_bytes(&self) -> U8Vec {
        self.to_bytes_with_level(6)
    }

    /// Compresses the archive into ZIP bytes (`level` 0 stores uncompressed; 1-9 deflates).
    ///
    /// # Arguments
    ///
    /// * `level` - Level value as `u8` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// Resulting `U8Vec` value from `Zip::to_bytes_with_level`.
    #[must_use]
    pub fn to_bytes_with_level(&self, level: u8) -> U8Vec {
        #[cfg(feature = "zip")]
        {
            use azul_layout::zip::ZipWriteConfig;
            let cfg = if level == 0 {
                ZipWriteConfig::store()
            } else {
                ZipWriteConfig::deflate(level)
            };
            self.archive()
                .and_then(|z| z.to_bytes(&cfg).ok())
                .map_or_else(|| U8Vec::from_vec(Vec::new()), U8Vec::from_vec)
        }
        #[cfg(not(feature = "zip"))]
        {
            let _ = level;
            announce_zip_stub("Zip::to_bytes");
            U8Vec::from_vec(Vec::new())
        }
    }

    /// Write the archive to `path`. `true` on success.
    ///
    /// # Arguments
    ///
    /// * `path` - Filesystem or resource path string (for example `"./output/report.pdf"`).
    ///
    /// # Returns
    ///
    /// `true` if `to_file` succeeded or matched, or `false` otherwise.
    pub fn to_file(&self, path: AzString) -> bool {
        #[cfg(feature = "zip")]
        {
            use azul_layout::zip::ZipWriteConfig;
            self.archive().is_some_and(|z| {
                z.to_file(
                    std::path::Path::new(path.as_str()),
                    &ZipWriteConfig::default(),
                )
                .is_ok()
            })
        }
        #[cfg(not(feature = "zip"))]
        {
            let _ = path;
            announce_zip_stub("Zip::to_file");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_survive_a_round_trip_through_the_handle() {
        let mut z = Zip::new();
        z.add_file("a.txt".into(), U8Vec::from_vec(b"hello".to_vec()));
        z.add_file("dir/b.bin".into(), U8Vec::from_vec(vec![0u8, 1, 2, 3]));

        assert_eq!(z.file_count(), 2);
        assert_eq!(z.file_path(0).as_str(), "a.txt");
        assert_eq!(z.get_file("dir/b.bin".into()).as_ref(), &[0u8, 1, 2, 3]);
        assert!(z.contains("a.txt".into()));
        assert!(!z.contains("missing".into()));
    }

    #[cfg(feature = "zip")]
    #[test]
    fn bytes_written_by_the_handle_parse_back_to_the_same_entries() {
        let mut z = Zip::new();
        z.add_file("notes.json".into(), U8Vec::from_vec(b"{\"n\":1}".to_vec()));
        z.add_file("audio/clip0.wav".into(), U8Vec::from_vec(vec![7u8; 512]));

        let bytes = z.to_bytes();
        assert!(!bytes.as_ref().is_empty(), "compression produced nothing");

        let back = Zip::from_bytes(bytes);
        assert_eq!(back.file_count(), 2);
        assert_eq!(back.get_file("notes.json".into()).as_ref(), b"{\"n\":1}");
        assert_eq!(back.get_file("audio/clip0.wav".into()).as_ref().len(), 512);
    }

    /// A program that opens an archive, adds a file and writes it back would have replaced one it could
    /// not read by one with only the new file in it.
    #[test]
    fn an_archive_that_cannot_be_read_is_never_written_over() {
        let path = std::env::temp_dir().join(format!("azul-zip-refused-{}.zip", std::process::id()));
        std::fs::write(&path, b"not an archive").unwrap();
        let name = || AzString::from(path.to_str().unwrap().to_string());

        let opened = Zip::from_file(name());
        for mut zip in [opened.clone(), opened] {
            assert!(!zip.is_valid());
            zip.add_file("new.txt".into(), U8Vec::from_vec(b"new".to_vec()));
            assert_eq!(zip.file_count(), 0);
            assert!(zip.to_bytes().as_ref().is_empty());
            assert!(!zip.to_file(name()), "nothing to write");
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"not an archive");
        std::fs::remove_file(&path).unwrap();

        assert!(!Zip::from_file(name()).is_valid(), "a file that is not there");
        assert!(!Zip::from_bytes(U8Vec::from_vec(b"no".to_vec())).is_valid());
        assert!(Zip::new().is_valid(), "an empty archive is one");
        assert!(Zip::new().clone().is_valid());
    }

    #[cfg(feature = "zip")]
    #[test]
    fn an_archive_over_a_limit_is_no_archive() {
        let mut z = Zip::new();
        z.add_file("a".into(), U8Vec::from_vec(vec![0; 1000]));
        z.add_file("b".into(), U8Vec::from_vec(vec![0; 1000]));
        let read = |file, total, entries| Zip::from_bytes_with_limits(z.to_bytes(), file, total, entries);
        assert_eq!(read(0, 0, 0).file_count(), 2);
        assert_eq!(read(1000, 2000, 2).file_count(), 2);
        for refused in [read(999, 0, 0), read(0, 1999, 0), read(0, 0, 1)] {
            assert!(!refused.is_valid());
            assert_eq!(refused.file_count(), 0);
        }
    }

    #[test]
    fn a_cloned_handle_owns_its_own_copy() {
        // A shallow clone would leave `copy` pointing at freed memory here.
        let copy = {
            let mut z = Zip::new();
            z.add_file("x".into(), U8Vec::from_vec(b"y".to_vec()));
            z.clone()
        };
        assert_eq!(copy.file_count(), 1);
        assert_eq!(copy.get_file("x".into()).as_ref(), b"y");
    }
}
