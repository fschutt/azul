//! Where a folder's repository lives on the web: the address of its remote and the addresses of the forge's web pages.
//! The code is azlin-forge's ([`azul_forge::origin`]), which AzDrive reads its folders with too.

pub use azul_forge::origin::{config_file, find_repo, remote_url, url_in, web_url, Repo, Web};

#[cfg(test)]
use std::path::PathBuf;

#[cfg(test)]
#[path = "origin_test.rs"]
mod tests;
