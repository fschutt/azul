//! A client that asks a server for one page as fast as the server answers, and the price of the parts of an answer. `bench/run.sh` runs both
//! and writes the table; nothing here is part of the program.
//!
//!     load ask ADDRESS HOST PATH [name=value ...]
//!         tls=1|0  mode=keep|304|new|resume  connections=100  threads=4  cores=8-15  seconds=5  encoding=br  pid=PID (the server, for its CPU time and memory)
//!         h2=8 (so many requests at the same time on each connection, over HTTP/2)  group=768|1024 (the key exchange: X25519 with ML-KEM-768 as browsers do, or P-384 with ML-KEM-1024)
//!         rate=5000 (so many a second and no more, for the time a visitor waits)
//!     load parts ROOT HOST PATH      ROOT is the folder of a proxy that has the page on its disk
//!
//! Every connection asks for the next page when it has the last one whole (a closed loop), so the numbers say what the server can do and not
//! how long a queue gets. An answer that is not the one that was asked for ends the run.

#[cfg(target_os = "linux")]
#[path = "load_linux.rs"]
mod linux;

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
    #[cfg(not(target_os = "linux"))]
    eprintln!("this measures the hot threads, which only Linux has");
}
