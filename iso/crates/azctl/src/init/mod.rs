//! `init`, PID 1 of the image (§4.8). Built in M1; until then a stub that keeps the kernel alive.

pub fn main(_args: &[String]) {
    eprintln!("azctl init: not built yet (M1)");
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
