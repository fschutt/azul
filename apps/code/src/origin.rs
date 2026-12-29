//! Where a folder's repository lives on the web: the address of its remote and the addresses of the forge's web pages.
//! The code is azlin-forge's ([`azul_forge::origin`]), which AzDrive reads its folders with too.

pub use azul_forge::origin::{find_repo, remote_url, web_url, Web};
