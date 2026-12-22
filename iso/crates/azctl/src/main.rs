//! `azctl`: the command line of the azctl library (src/lib.rs). The process's arguments and its
//! stdio go in, the exit code comes out; everything else is the library's.

#![deny(unsafe_code)]

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(azctl::run(args, azctl::Io::stdio()));
}
