//! The files of an encrypted drive as chunks.
//!
//! A file is cut into chunks of 256 KiB to 4 MiB, at places that its content gives. Chunks that the drive has already are not uploaded a second time.
//! The new ones go into packs of a few MiB, and a pack is one object of the bucket, or of the storage of a space.
//!
//! Example: Anna changes one page in a file of 500 MiB. The cut finds the same places again on both sides of the page, so one chunk or two are new, and
//! one small pack goes up. Her older version stays whole: its pointer names the old chunk.
//!
//! | part | what it holds |
//! |---|---|
//! | [`file`] | the pointer of one version of a file, which lies in the index of the drive |

pub mod file;

pub use file::ChunkedFile;
