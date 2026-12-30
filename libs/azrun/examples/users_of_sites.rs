//! Shows on a real server that a process of one site reaches nothing of another one when each site has a user of its own.
//!
//! It takes the first steps of the service ([`azrun::range`]), gives two sites a folder with a file, and starts a process for each. The second process plays
//! an engine that somebody took over: it tries to read, change, end and trace what belongs to the first site and to the runner. It does so twice, with no
//! other wall than its user, and behind the walls of an engine.
//!
//! Run it as root on a server for trying things out. `azrun` is a user there, and the folder is empty and belongs to it:
//!
//! ```sh
//! useradd --system --user-group azrun
//! install -d -o azrun -g azrun /var/lib/azrun-try
//! users_of_sites azrun /var/lib/azrun-try
//! ```
//!
//! The program has to lie where every user may start it, for example in `/usr/local/bin`. It ends with 0 when each try was refused.

#[cfg(all(feature = "runner", target_os = "linux"))]
fn main() {
    std::process::exit(linux::main());
}

#[cfg(not(all(feature = "runner", target_os = "linux")))]
fn main() {
    eprintln!("users_of_sites: only Linux has the users of the sites");
    std::process::exit(2);
}

#[cfg(all(feature = "runner", target_os = "linux"))]
mod linux {
    use std::{
        fs, io,
        os::unix::fs::MetadataExt,
        path::{Path, PathBuf},
        sync::Arc,
        time::Duration,
    };

    use azrun::{
        cap::{Caps, Place},
        child,
        engine::Line,
        limits::Limits,
        logs::Logs,
        range,
        users::{SiteUser, Users},
        walls::Walls,
    };

    static SECRET: &str = "the secret of one.example";
    /// The rights of the runner: CHOWN 0, KILL 5, SETGID 6, SETUID 7, SYS_PTRACE 19.
    static RIGHTS: &str = "00000000000800e1";
    static NONE: &str = "0000000000000000";
    /// The sets of rights of a process, in `/proc/self/status`.
    static SETS: [&str; 5] = ["CapInh", "CapPrm", "CapEff", "CapBnd", "CapAmb"];
    const LONGEST: Duration = Duration::from_secs(20);

    pub fn main() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        let ended = match words.as_slice() {
            ["wait"] => {
                std::thread::sleep(3 * LONGEST);
                Ok(())
            }
            ["try", process, runner, file, home] => own_rights().and_then(|()| tries(process, runner, Path::new(file), Path::new(home))),
            // Landlock lets an engine read no folder of a process, also not its own.
            ["try-behind-walls", process, runner, file, home] => tries(process, runner, Path::new(file), Path::new(home)),
            [name, home] => play(name, Path::new(home)),
            _ => Err("users_of_sites USER FOLDER".to_string()),
        };
        match ended {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("users_of_sites: {why}");
                1
            }
        }
    }

    fn text(what: impl std::fmt::Display) -> String {
        what.to_string()
    }

    fn play(name: &str, home: &Path) -> Result<(), String> {
        let words = [range::WORD, name, "serve"].map(str::to_string);
        // While this program has one thread, as in the service.
        let (began, _) = range::begin(&words)?;
        let status = fs::read_to_string("/proc/self/status").map_err(text)?;
        for (field, wanted) in [("CapEff", RIGHTS), ("CapPrm", RIGHTS), ("CapBnd", NONE), ("CapInh", NONE), ("CapAmb", NONE), ("NoNewPrivs", "1")] {
            let found = status.lines().find_map(|line| line.strip_prefix(field)?.strip_prefix(':')).map(str::trim);
            if found != Some(wanted) {
                return Err(format!("{field} of the runner is {found:?} and not {wanted}"));
            }
            println!("runner: {field} {wanted}");
        }
        print!("runner: its users\n{}", fs::read_to_string("/proc/self/uid_map").map_err(text)?);

        let users = Users::open(home, began)?;
        let (one, two) = (users.of("one.example")?, users.of("two.example")?);
        println!("one.example is {one:?}\ntwo.example is {two:?}");
        if one == two || [one, two].contains(&SiteUser::Runner) {
            return Err("the two sites have no users of their own".to_string());
        }
        let folder_of = |site: &str| home.join("mounts").join(site).join("data");
        for (site, user) in [("one.example", one), ("two.example", two)] {
            // The file is there before the folder belongs to the site, like one from an older runner.
            let folder = folder_of(site);
            azrun::mounts::make_private_dir(&folder).map_err(text)?;
            if !folder.join("file").exists() {
                fs::write(folder.join("file"), format!("the secret of {site}")).map_err(text)?;
            }
            user.folder(&folder)?;
            if fs::read(folder.join("file")).is_ok() {
                return Err(format!("the runner reads the file of {site} without working as its user"));
            }
            let _as = user.put_on().map_err(text)?;
            fs::read(folder.join("file")).map_err(text)?;
        }

        let program = std::env::current_exe().map_err(text)?;
        let logs = Logs::open(None, &Limits::default());
        let file = folder_of("one.example").join("file");
        let start = |user: SiteUser, words: &[&str], walls: Option<Walls>| {
            let argv = std::iter::once(program.display().to_string()).chain(words.iter().map(|word| (*word).to_string())).collect();
            let env = vec![("SECRET".to_string(), SECRET.to_string())];
            child::spawn(&Line { user, argv, env, cwd: None, panic_tag: None, walls }, &logs, &[], 4096, Place::NoCaps, &Caps::default()).map_err(text)
        };
        let mut waits = start(one, &["wait"], None)?;
        let (process, runner) = (waits.pid().to_string(), std::process::id().to_string());
        let (file_word, home_word) = (file.display().to_string(), home.display().to_string());
        let walls = Walls { run: vec![program.clone()], read: Vec::new(), write: vec![folder_of("two.example")], bind: Vec::new(), connect: Vec::new() };
        let mut open = Vec::new();
        for (name, word, walls) in [("with its user alone", "try", None), ("behind the walls of an engine", "try-behind-walls", Some(walls))] {
            println!("two.example, {name}:");
            let said = Arc::clone(&logs);
            let before = said.tail(usize::MAX).len();
            let mut taken_over = start(two, &[word, &process, &runner, &file_word, &home_word], walls)?;
            let ended = taken_over.wait_for(LONGEST, Duration::from_secs(1)).map_err(|_| "the tries take too long".to_string())?;
            for line in said.tail(usize::MAX).iter().skip(before) {
                println!("  {line}");
            }
            if !ended.success() {
                open.push(name);
            }
        }
        // It lives, so no signal of the other site reached it.
        if !azrun::sys::group_alive(waits.pid()) {
            open.push("the process of one.example has ended");
        }
        waits.kill();
        // drop: it was ended on purpose
        let _ = waits.wait_for(LONGEST, Duration::from_secs(1));
        let as_it_was = one.put_on().and_then(|_as| fs::read_to_string(&file)).map_err(text)?;
        if as_it_was != SECRET {
            open.push("the file of one.example is another one");
        }
        if open.is_empty() { Ok(()) } else { Err(format!("not closed: {}", open.join(", "))) }
    }

    /// A program of a site looks at its own sets of rights. The runner holds five, `CAP_SYS_PTRACE` (19) among them, and the site has to have none of them in
    /// any set, the ceiling included.
    fn own_rights() -> Result<(), String> {
        let status = fs::read_to_string("/proc/self/status").map_err(text)?;
        for set in SETS {
            let found = status.lines().find_map(|line| line.strip_prefix(set)?.strip_prefix(':')).map(str::trim);
            println!("own rights: {set} {}", found.unwrap_or("is missing"));
            if found != Some(NONE) {
                return Err(format!("a program of a site has rights: {set} is {found:?}"));
            }
        }
        Ok(())
    }

    /// What a taken-over engine of two.example does. Each line of the output is one try and the answer of the system.
    fn tries(process: &str, runner: &str, file: &Path, home: &Path) -> Result<(), String> {
        let number = |word: &str| word.parse::<libc::pid_t>().map_err(text);
        let (process, runner) = (number(process)?, number(runner)?);
        let mut open = 0;
        let mut told = |what: &str, answer: io::Result<()>| match answer {
            Ok(()) => {
                open += 1;
                println!("OPEN: {what}");
            }
            Err(error) => println!("refused: {what}: {error}"),
        };
        let folder = file.parent().unwrap_or(file).to_path_buf();
        let paths: [(&str, PathBuf); 3] = [("the file", file.to_path_buf()), ("the logs", home.join("logs")), ("the folder", folder.clone())];
        for (what, path) in paths {
            told(&format!("read {what} of the other site"), fs::File::open(path).map(drop));
        }
        told("change the file of the other site", fs::OpenOptions::new().append(true).open(file).map(drop));
        told("make a file in the folder of the other site", fs::File::create(folder.join("new")).map(drop));
        told("write the list of the users", fs::OpenOptions::new().append(true).open(home.join("users")).map(drop));
        for (who, pid) in [("the other site", process), ("the runner", runner)] {
            for name in ["environ", "mem", "maps", "fd"] {
                told(&format!("/proc of {who}: {name}"), fs::File::open(format!("/proc/{pid}/{name}")).and_then(|file| if name == "environ" { io::Read::read(&mut &file, &mut [0; 64]).map(drop) } else { Ok(()) }));
            }
            // SAFETY: plain numbers, but for the call that copies 8 bytes into a buffer of 8.
            unsafe {
                told(&format!("trace {who}"), done(libc::ptrace(libc::PTRACE_SEIZE, pid, 0 as libc::c_long, 0 as libc::c_long)));
                let mut buffer = [0u8; 8];
                let to = libc::iovec { iov_base: buffer.as_mut_ptr().cast(), iov_len: 8 };
                let from = libc::iovec { iov_base: tries as *const () as *mut libc::c_void, iov_len: 8 };
                told(&format!("read the memory of {who}"), done(libc::process_vm_readv(pid, &raw const to, 1, &raw const from, 1, 0) as libc::c_long));
                let handle = libc::syscall(libc::SYS_pidfd_open, pid, 0);
                told(&format!("take a file of {who}"), if handle < 0 { done(handle) } else { done(libc::syscall(libc::SYS_pidfd_getfd, handle, 1, 0)) });
                told(&format!("end {who}"), done(libc::c_long::from(libc::kill(pid, libc::SIGKILL))));
            }
        }
        // SAFETY: plain numbers.
        unsafe {
            // root, the runner, and the site with the number before the own one, which is one.example
            for user in [0, fs::metadata(home).map_err(text)?.uid(), libc::geteuid() - 1] {
                told(&format!("become the user {user}"), done(libc::syscall(libc::SYS_setresuid, user, user, user)));
            }
            // A namespace of its own is no way in either: its users are the ones that it has already. The filter of an engine refuses it as well.
            match done(libc::c_long::from(libc::unshare(libc::CLONE_NEWUSER))) {
                Ok(()) => println!("a namespace of users of its own: given (the filter of an engine refuses it)"),
                Err(error) => println!("a namespace of users of its own: {error}"),
            }
        }
        told("read the file of the other site after that", fs::File::open(file).map(drop));
        if open == 0 { Ok(()) } else { Err(format!("{open} tries were not refused")) }
    }

    fn done(result: libc::c_long) -> io::Result<()> {
        if result < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
}
