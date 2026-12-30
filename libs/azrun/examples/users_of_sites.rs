//! Shows on a real server that a process of one site reaches nothing of another one when each site has a user of its own.
//!
//! It takes the first steps of the service ([`azrun::range`]), gives two sites a folder with a file, and starts a process for each. The second process plays
//! an engine that somebody took over: it tries to read, change, end and trace what belongs to the first site and to the runner. It does so twice, with no
//! other wall than its user, and behind the walls of an engine.
//!
//! The runner itself tries to reach what is outside of its range: the first process of the machine, and one of its own user that was started before the range
//! was made. Then come the folders on the crossing from one user for all sites to a user for each: before the mark no site gets a user; after it one site
//! whose handover was stopped in the middle goes on, and one with a file of root, one with a second name of a file and one behind a link stay as they are.
//!
//! Run it as root on a server for trying things out. `azrun` is a user there, and the folder is empty and belongs to it:
//!
//! ```sh
//! useradd --system --user-group azrun
//! install -d -o azrun -g azrun /var/lib/azrun-try
//! users_of_sites azrun /var/lib/azrun-try
//! ```
//!
//! The program has to lie where every user may start it, for example in `/usr/local/bin`. It ends with 0 when each try was refused. The folder has to be a new
//! one each time: the crossing happens once.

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
        os::unix::{fs::MetadataExt, process::CommandExt},
        path::{Path, PathBuf},
        process::{Command, Stdio},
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
        users::{self, NoUser, SiteUser, Users},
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
        let program = std::env::current_exe().map_err(text)?;
        let numbers = range::fits(name).map_err(text)?;
        // A process of the same user, but outside of the range. It is there before the range is, because this program cannot start one there afterwards.
        let mut outside = Command::new(&program).arg("wait").uid(numbers.user).gid(numbers.group).stdin(Stdio::null()).spawn().map_err(text)?;
        let done = play_beside(name, home, &program, numbers, outside.id());
        // drop: it may have ended by itself, and the answer above is what counts
        let _ = outside.kill().and_then(|()| outside.wait());
        done
    }

    /// Gives `path` and all below it to the user and the group of azrun, as `chown -R` does. A link gets the owner, and nobody goes through it.
    fn given(path: &Path, numbers: range::Numbers) -> Result<(), String> {
        let failed = |error: std::io::Error| format!("{}: {error}", path.display());
        std::os::unix::fs::lchown(path, Some(numbers.user), Some(numbers.group)).map_err(failed)?;
        if fs::symlink_metadata(path).map_err(failed)?.is_dir() {
            for entry in fs::read_dir(path).map_err(failed)? {
                given(&entry.map_err(failed)?.path(), numbers)?;
            }
        }
        Ok(())
    }

    fn play_beside(name: &str, home: &Path, program: &Path, numbers: range::Numbers, outside: u32) -> Result<(), String> {
        // The folders as a runner with one user for all sites leaves them, and in one of them a file of root, which no way of azrun changes.
        for site in ["one.example", "root.example", "names.example", "link.example", "half.example"] {
            let folder = home.join("mounts").join(site).join("data/deep");
            fs::create_dir_all(&folder).and_then(|()| fs::write(folder.join("file"), "of before")).map_err(|error| format!("{}: {error}", folder.display()))?;
        }
        let names = home.join("mounts/names.example/data/deep/file");
        fs::hard_link(&names, home.join("mounts/one.example/second-name")).map_err(text)?;
        given(home, numbers)?;
        fs::write(home.join("mounts/root.example/data/deep/of-root"), "of root").map_err(text)?;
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
        if !users.is_before_the_crossing() || users.of("one.example") != Err(NoUser::BeforeTheCrossing) || home.join("users").exists() {
            return Err("a home with folders of before is not before the crossing".to_string());
        }
        expect(SiteUser::Runner, &home.join("mounts/one.example/data/deep/file"), numbers.user)?;
        println!("before the crossing: no site gets a user, and the folders are the ones of azrun");
        half_way(home, &users)?;
        users.cross()?;
        let of = |site: &str| users.of(site).map_err(text);
        let (one, two) = (of("one.example")?, of("two.example")?);
        println!("one.example is {one:?}\ntwo.example is {two:?}");
        if one == two || [one, two].contains(&SiteUser::Runner) {
            return Err("the two sites have no users of their own".to_string());
        }
        let folder_of = |site: &str| home.join("mounts").join(site).join("data");
        for (site, user) in [("one.example", one), ("two.example", two)] {
            let folder = folder_of(site);
            user.folder(&folder)?;
            user.put_on().and_then(|_as| fs::write(folder.join("file"), format!("the secret of {site}"))).map_err(text)?;
            if fs::read(folder.join("file")).is_ok() {
                return Err(format!("the runner reads the file of {site} without working as its user"));
            }
            let _as = user.put_on().map_err(text)?;
            fs::read(folder.join("file")).map_err(text)?;
        }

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
        let walls = Walls { run: vec![program.to_path_buf()], read: Vec::new(), write: vec![folder_of("two.example")], bind: Vec::new(), connect: Vec::new() };
        let mut open = Vec::new();
        println!("the runner, at what is outside of its range:");
        for (who, pid) in [("the first process", 1), ("a process of its own user", outside)] {
            let pid = i32::try_from(pid).map_err(text)?;
            for (what, answer) in reach(pid).into_iter().chain([("trace", trace(pid))]) {
                match answer {
                    Ok(()) => {
                        println!("  OPEN: {what} {who}");
                        open.push("the runner reaches out of its range");
                    }
                    Err(error) => println!("  refused: {what} {who}: {error}"),
                }
            }
        }
        // The same try at a process of a site has to pass: the watch over an engine needs it, and it shows that the tries above ask for something.
        for (what, answer) in reach(i32::try_from(waits.pid()).map_err(text)?) {
            answer.map_err(|error| format!("the runner may not {what} one.example: {error}"))?;
        }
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
        folders(home, &users, numbers)?;
        if open.is_empty() { Ok(()) } else { Err(format!("not closed: {}", open.join(", "))) }
    }

    /// What one process may do with another one, and the answers of the system.
    fn reach(pid: libc::pid_t) -> [(&'static str, io::Result<()>); 2] {
        // SAFETY: plain numbers, but for the call that copies 8 bytes into a buffer of 8.
        unsafe {
            let mut buffer = [0u8; 8];
            let to = libc::iovec { iov_base: buffer.as_mut_ptr().cast(), iov_len: 8 };
            // All these processes are this same program, but each has its own places in memory: a wrong address is the answer of a kernel that let the call in.
            let from = libc::iovec { iov_base: reach as *const () as *mut libc::c_void, iov_len: 8 };
            let read = match done(libc::process_vm_readv(pid, &raw const to, 1, &raw const from, 1, 0) as libc::c_long) {
                Err(error) if error.raw_os_error() == Some(libc::EFAULT) => Ok(()),
                read => read,
            };
            let handle = libc::syscall(libc::SYS_pidfd_open, pid, 0);
            let taken = if handle < 0 { done(handle) } else { done(libc::syscall(libc::SYS_pidfd_getfd, handle, 1, 0)) };
            [("read the memory of", read), ("take a file of", taken)]
        }
    }

    /// Only one process can trace another one, so a try that passes stands in the way of the next one.
    fn trace(pid: libc::pid_t) -> io::Result<()> {
        // SAFETY: plain numbers.
        done(unsafe { libc::ptrace(libc::PTRACE_SEIZE, pid, 0 as libc::c_long, 0 as libc::c_long) })
    }

    /// Whose `path` is, looked at as `who`: the runner may not look into the folder of a site.
    fn expect(who: SiteUser, path: &Path, wanted: u32) -> Result<(), String> {
        let _as = who.put_on().map_err(text)?;
        let found = fs::symlink_metadata(path).map(|meta| meta.uid()).map_err(|error| format!("{}: {error}", path.display()))?;
        if found == wanted { Ok(()) } else { Err(format!("{} belongs to {found} and not to {wanted}", path.display())) }
    }

    /// A runner before this one gave a part of the folder away and was stopped. It is made here with the user that the site gets later: the numbers begin with
    /// the third one of the range, in the order of the questions, and `half.example` is asked for third.
    fn half_way(home: &Path, users: &Users) -> Result<(), String> {
        let SiteUser::Own { user: trial, .. } = users.of_the_trial() else { return Err("there is no user for the trial".to_string()) };
        let user = SiteUser::Own { user: trial + 3, group: trial + 3 };
        let folder = home.join("mounts/half.example/data/given");
        azrun::mounts::make_private_dir(&folder).and_then(|()| fs::write(folder.join("file"), "given")).map_err(text)?;
        user.folder(&folder)?;
        expect(user, &folder.join("file"), trial + 3)
    }

    /// The folders of the sites on the crossing.
    fn folders(home: &Path, users: &Users, numbers: range::Numbers) -> Result<(), String> {
        let of = |site: &str| users.of(site).map_err(text);
        let half = of("half.example")?;
        let SiteUser::Own { user, .. } = half else { return Err("half.example has no user of its own".to_string()) };
        for name in ["", "given/file", "deep", "deep/file"] {
            expect(half, &home.join("mounts/half.example/data").join(name), user)?;
        }
        println!("a folder that was given in part: the rest follows");

        // The folder of this site lies elsewhere, and a link stands in its place.
        let link = home.join("mounts/link.example/link");
        std::os::unix::fs::symlink(home.join("mounts/link.example/data"), &link).map_err(text)?;
        for (site, says, file) in [("root.example", "deep/of-root", "deep/file"), ("names.example", "has a second name", "deep/file"), ("link.example", "is a link", "deep/file")] {
            let why = match users.of(site) {
                Ok(user) => return Err(format!("{site} got {user:?}, and something was in the way")),
                Err(why) => why.to_string(),
            };
            if !why.contains(says) || users.kept_out().0.get(site) != Some(&why) {
                return Err(format!("{site} stays down for another reason: {why}"));
            }
            for path in ["", file] {
                expect(SiteUser::Runner, &home.join("mounts").join(site).join("data").join(path), numbers.user)?;
            }
            println!("stays as it was: {why}");
        }

        let preview = home.join("previews/half.example/v1/data");
        let made = |path: &Path| azrun::mounts::make_private_dir(path).and_then(|()| fs::write(path.join("file"), "x")).map_err(|error| format!("{}: {error}", path.display()));
        made(&preview.join("deep"))?;
        half.folder(&preview)?;
        if fs::read_dir(&preview).is_ok() {
            return Err("the runner looks into the folder of a preview without working as its site".to_string());
        }
        half.remove(&preview).map_err(|error| format!("the folder of a preview is not taken away: {error}"))?;
        // the way of the runner to a preview that begins again
        made(&preview)?;
        half.remove(&preview).map_err(|error| format!("a folder that was not given yet is not taken away: {error}"))?;
        if preview.exists() {
            return Err("the folder of a preview is still there".to_string());
        }
        println!("the folder of a preview: taken away");

        // The next start of the runner finds the mark and the numbers.
        let again = Users::open(home, range::Began::With(numbers))?;
        if again.is_before_the_crossing() || again.of("half.example") != Ok(half) || users::one_for_all(home).is_ok() {
            return Err("the next start does not find the users of the sites".to_string());
        }
        println!("the next start: the same users, and none with one user for all");
        Ok(())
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
            for (what, answer) in reach(pid).into_iter().chain([("trace", trace(pid))]) {
                told(&format!("{what} {who}"), answer);
            }
            // SAFETY: plain numbers.
            unsafe {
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
