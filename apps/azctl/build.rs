//! AzCtl's release is one executable with libazul linked into it: it holds the release signing
//! flow, so it must run on its own, and one signed file is what a signature covers. azul links
//! whatever `AZ_LINK_PATH` names (its `dll/build_link.rs`): a static archive (`libazul.a`) is
//! linked in, a shared library (or a folder holding one) is loaded at run time. So a release
//! build stops here unless `AZ_LINK_PATH` names a static archive. A debug build may load the
//! shared library (a quick relink while working on AzCtl), and so may a release built with the
//! `dynamic-dev` feature.

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=AZ_LINK_PATH");
    println!("cargo:rerun-if-changed=build.rs");
    let release = std::env::var("PROFILE").is_ok_and(|p| p == "release");
    let dynamic_dev = std::env::var_os("CARGO_FEATURE_DYNAMIC_DEV").is_some();
    if !release || dynamic_dev {
        return;
    }
    let path = std::env::var("AZ_LINK_PATH").unwrap_or_default();
    let is_archive = Path::new(&path)
        .extension()
        .is_some_and(|e| e == "a" || e == "lib");
    if !is_archive {
        panic!(
            "\nAzCtl's release links libazul in, so it runs on its own (it signs releases):\n  \
             set AZ_LINK_PATH to libazul.a, which azul's `cargo build -r -p azul-dll --features \
             build-dll` writes next to libazul.dylib (azul's target/release/libazul.a);\n  \
             AZ_LINK_PATH is {:?}.\n  \
             For a quick release that loads libazul.dylib at run time (development only), build \
             with --features dynamic-dev.\n",
            path
        );
    }
}
