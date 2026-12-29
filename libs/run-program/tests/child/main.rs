//! What the tests start. The first argument says what it does.

use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    time::Duration,
};

fn wait() -> ! {
    std::thread::sleep(Duration::from_secs(120));
    std::process::exit(99)
}

/// Starts this program again with `word`, on our outputs.
fn again(word: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.arg(word).stdin(Stdio::null());
    command
}

fn say(text: &str) {
    println!("{text}");
    std::io::stdout().flush().unwrap();
}

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let number = |at: usize| words.get(at).and_then(|word| word.parse::<usize>().ok()).unwrap_or(0);
    match words[0].as_str() {
        // so many MiB to both outputs, in turn
        "flood" => {
            let piece = vec![b'x'; 1 << 20];
            for _ in 0..number(1) {
                std::io::stdout().write_all(&piece).unwrap();
                std::io::stderr().write_all(&piece).unwrap();
            }
        }
        "wait" => wait(),
        "say-and-wait" => {
            say("here");
            wait()
        }
        "code" => std::process::exit(i32::try_from(number(1)).unwrap()),
        // its input to its output, piece by piece
        "echo" => {
            let mut piece = [0u8; 4096];
            loop {
                let count = std::io::stdin().read(&mut piece).unwrap();
                if count == 0 {
                    break;
                }
                std::io::stdout().write_all(&piece[..count]).unwrap();
            }
            std::process::exit(7);
        }
        // a child with our outputs that lives on, and its number
        "leaves-a-child" => {
            let child = again("wait").spawn().unwrap();
            say(&child.id().to_string());
        }
        // the same, and waits itself
        "waits-with-a-child" => {
            let child = again("wait").spawn().unwrap();
            say(&child.id().to_string());
            wait()
        }
        // the child gets a session of its own
        #[cfg(unix)]
        "leaves-a-far-child" => {
            let mut command = again("wait");
            // SAFETY: setsid is allowed between fork and exec.
            unsafe {
                std::os::unix::process::CommandExt::pre_exec(&mut command, || {
                    libc::setsid();
                    Ok(())
                });
            }
            let child = command.spawn().unwrap();
            say(&child.id().to_string());
        }
        // ends by force only
        #[cfg(unix)]
        "stubborn" => {
            // SAFETY: SIGTERM is ignored from here on.
            unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
            say("ready");
            wait()
        }
        #[cfg(unix)]
        "terminal" => say(if std::fs::File::open("/dev/tty").is_ok() { "terminal" } else { "none" }),
        "variable" => say(&std::env::var(&words[1]).unwrap_or_else(|_| "not set".to_string())),
        "folder" => say(&std::env::current_dir().unwrap().display().to_string()),
        other => panic!("{other}"),
    }
}
