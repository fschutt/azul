//! Processes that really crash. The program starts its own file as the service (`service` as the first argument) in a folder with a plan: line N
//! says what the Nth start does. It has no test harness, because the threads of one would take the signals.

#[cfg(not(unix))]
fn main() {
    println!("running 0 tests: this system has no signals");
}

#[cfg(unix)]
fn main() {
    unix::main();
}

#[cfg(unix)]
mod unix {
    use std::{
        fs,
        io::Write,
        os::unix::process::{CommandExt, ExitStatusExt},
        path::{Path, PathBuf},
        process::{Child, Command, Stdio},
        time::{Duration, Instant},
    };

    use azlin_service_parent::{begin, Part, PARENT_GONE, VARIABLE};

    const FOLDER: &str = "CRASH_TEST_FOLDER";
    /// No test takes longer.
    const LIMIT: Duration = Duration::from_secs(20);

    type Test = (&'static str, fn(&Bed) -> Result<(), String>);

    static TESTS: [Test; 12] = [
        ("a_crash_of_every_kind_is_started_again", every_kind),
        ("a_killed_service_is_started_again", killed),
        ("the_service_ends_with_its_parent", parent_killed),
        ("a_wrong_command_is_answered_once", wrong_command),
        ("a_service_that_asks_is_started_again", asks),
        ("an_orderly_end_is_the_end", orderly),
        ("a_pause_ends_at_once_when_asked", pause),
        ("a_program_of_the_service_does_not_get_the_variable", variable),
        ("a_service_without_its_parent_does_not_begin", no_parent),
        ("an_ignored_hangup_stays_ignored", hangup),
        ("the_service_gets_no_blocked_signals", no_mask),
        ("a_service_that_is_asked_to_end_itself_stays_ended", asked_itself),
    ];

    pub fn main() {
        if std::env::args().nth(1).as_deref() == Some("service") {
            match begin("crash-test", &[75]) {
                Part::Over(code) => std::process::exit(code),
                Part::Service => service(Path::new(&std::env::var_os(FOLDER).expect("the folder of the test"))),
            }
        }
        println!("\nrunning {} tests", TESTS.len());
        let began = Instant::now();
        let mut failed = 0;
        for (name, test) in &TESTS {
            let bed = Bed::new(name);
            let done = test(&bed);
            println!("test {name} ... {}", if done.is_ok() { "ok" } else { "FAILED" });
            if let Err(why) = done {
                failed += 1;
                println!("  {why}\n  starts: {:?}\n  said: {}", bed.starts(), fs::read_to_string(bed.0.join("said")).unwrap_or_default());
            }
        }
        let word = if failed == 0 { "ok" } else { "FAILED" };
        println!("\ntest result: {word}. {} passed; {failed} failed; 0 ignored; 0 measured; 0 filtered out; finished in {:.2}s\n", TESTS.len() - failed, began.elapsed().as_secs_f32());
        std::process::exit(i32::from(failed > 0));
    }

    /// What the service of the tests does.
    fn service(folder: &Path) -> ! {
        let mut starts = fs::OpenOptions::new().create(true).append(true).open(folder.join("starts")).expect("the list of the starts");
        writeln!(starts, "{} {}", std::process::id(), i32::from(std::env::var_os(VARIABLE).is_some())).expect("one line");
        fs::write(folder.join("blocked"), blocked().join(" ")).expect("the mask");
        let number = fs::read_to_string(folder.join("starts")).expect("the list").lines().count();
        let plan = fs::read_to_string(folder.join("plan")).expect("the plan");
        let step = plan.lines().nth(number - 1).unwrap_or("stay");
        let raise = |signal| {
            // SAFETY: a signal to this process itself.
            unsafe { libc::raise(signal) };
        };
        match step {
            // Twice: the first one goes to the handler of Rust, which looks for a full stack and lets the faulty instruction run again. Here is none.
            "segv" => (raise(libc::SIGSEGV), raise(libc::SIGSEGV)).1,
            "abrt" => std::process::abort(),
            "panic" => panic!("as planned"),
            "stay" => {}
            code => std::process::exit(code.parse().expect("a code")),
        }
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    /// The signals that this thread, and so every program that it starts, does not get.
    fn blocked() -> Vec<String> {
        // SAFETY: the set is written by the call before it is read.
        unsafe {
            let mut now: libc::sigset_t = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut now);
            (1..32).filter(|signal| libc::sigismember(&now, *signal) == 1).map(azlin_service_parent::signal_text).collect()
        }
    }

    /// The folder of a test.
    struct Bed(PathBuf);

    impl Bed {
        fn new(name: &str) -> Bed {
            let folder = std::env::temp_dir().join(format!("azlin-crash-{}-{name}", std::process::id()));
            fs::create_dir_all(&folder).expect("a folder for the test");
            Bed(folder)
        }

        /// Starts the program with a plan.
        fn start(&self, plan: &str) -> Child {
            self.start_with(plan, |command| command)
        }

        /// The same with something else about its start, for example one more variable.
        fn start_with(&self, plan: &str, change: impl FnOnce(&mut Command) -> &mut Command) -> Child {
            fs::write(self.0.join("plan"), plan).expect("the plan");
            let said = fs::File::create(self.0.join("said")).expect("a file");
            let mut command = Command::new(std::env::current_exe().expect("this program"));
            change(command.arg("service"));
            // What a manager of the machine that runs the test says is not about these processes, and is taken away all the same.
            command.env(FOLDER, &self.0).env_remove("INVOCATION_ID").stdin(Stdio::null()).stdout(Stdio::null()).stderr(said).spawn().expect("the program starts")
        }

        /// The number of each start, and whether it had the variable.
        fn starts(&self) -> Vec<(i32, bool)> {
            let text = fs::read_to_string(self.0.join("starts")).unwrap_or_default();
            text.lines().filter_map(|line| line.split_once(' ')).filter_map(|(pid, has)| Some((pid.parse().ok()?, has == "1"))).collect()
        }

        /// Waits until the service was started `count` times and gives the last of them.
        fn wait_for(&self, count: usize) -> Result<i32, String> {
            until(&format!("start {count}"), || self.starts().get(count - 1).map(|(pid, _)| *pid))
        }
    }

    impl Drop for Bed {
        fn drop(&mut self) {
            for (pid, _) in self.starts() {
                send(pid, libc::SIGKILL);
            }
            // drop: a folder that is left in the folder for temporary files does no harm
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn until<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> Result<T, String> {
        let end = Instant::now() + LIMIT;
        loop {
            if let Some(found) = look() {
                return Ok(found);
            }
            if Instant::now() > end {
                return Err(format!("{what} did not come within {} s", LIMIT.as_secs()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn send(pid: i32, signal: i32) {
        // SAFETY: a signal to a process that this test started.
        unsafe { libc::kill(pid, signal) };
    }

    fn lives(pid: i32) -> bool {
        // SAFETY: signal 0 only asks.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// Ends the parent and gives its code; the service must be gone after it.
    fn end(parent: &mut Child, service: i32) -> Result<i32, String> {
        send(i32::try_from(parent.id()).expect("a number"), libc::SIGTERM);
        let code = code_of(parent)?;
        if lives(service) {
            return Err("the service outlived its parent".to_string());
        }
        Ok(code)
    }

    fn code_of(parent: &mut Child) -> Result<i32, String> {
        let status = until("the end of the parent", || parent.try_wait().ok().flatten())?;
        Ok(status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0)))
    }

    fn same<T: PartialEq + std::fmt::Debug>(what: &str, found: T, wanted: T) -> Result<(), String> {
        if found == wanted { Ok(()) } else { Err(format!("{what}: {found:?}, and not {wanted:?}")) }
    }

    fn every_kind(bed: &Bed) -> Result<(), String> {
        let mut parent = bed.start("segv\nabrt\npanic\nstay");
        let service = bed.wait_for(4)?;
        let said = fs::read_to_string(bed.0.join("said")).unwrap_or_default();
        for word in ["11 SIGSEGV and starts again now", "6 SIGABRT and starts again in 1 s", "code 101 and starts again in 2 s"] {
            if !said.contains(word) {
                return Err(format!("nobody said {word:?}"));
            }
        }
        same("the code of the parent", end(&mut parent, service)?, 143)
    }

    fn killed(bed: &Bed) -> Result<(), String> {
        let mut parent = bed.start("stay\nstay");
        let first = bed.wait_for(1)?;
        send(first, libc::SIGKILL);
        let second = bed.wait_for(2)?;
        same("a new process", first == second, false)?;
        same("the code of the parent", end(&mut parent, second)?, 143)
    }

    fn parent_killed(bed: &Bed) -> Result<(), String> {
        let mut parent = bed.start("stay");
        let service = bed.wait_for(1)?;
        parent.kill().map_err(|error| error.to_string())?;
        same("the parent", code_of(&mut parent)?, 137)?;
        until("the end of the service", || (!lives(service)).then_some(()))
    }

    fn wrong_command(bed: &Bed) -> Result<(), String> {
        same("the code of the parent", code_of(&mut bed.start("64"))?, 64)?;
        same("the starts", bed.starts().len(), 1)
    }

    fn asks(bed: &Bed) -> Result<(), String> {
        let mut parent = bed.start("75\nstay");
        let service = bed.wait_for(2)?;
        end(&mut parent, service).map(drop)
    }

    fn orderly(bed: &Bed) -> Result<(), String> {
        same("the code of the parent", code_of(&mut bed.start("0"))?, 0)?;
        same("the starts", bed.starts().len(), 1)
    }

    fn pause(bed: &Bed) -> Result<(), String> {
        // The pause after the fifth crash takes 8 s.
        let mut parent = bed.start("segv\nsegv\nsegv\nsegv\nsegv\nstay");
        bed.wait_for(5)?;
        std::thread::sleep(Duration::from_millis(500));
        let asked = Instant::now();
        send(i32::try_from(parent.id()).expect("a number"), libc::SIGTERM);
        same("the code of the parent", code_of(&mut parent)?, 143)?;
        same("the end within a second", asked.elapsed() < Duration::from_secs(1), true)?;
        same("the starts", bed.starts().len(), 5)
    }

    fn variable(bed: &Bed) -> Result<(), String> {
        let mut parent = bed.start("stay");
        let service = bed.wait_for(1)?;
        same("the variable in the service", bed.starts()[0].1, false)?;
        end(&mut parent, service).map(drop)
    }

    fn no_mask(bed: &Bed) -> Result<(), String> {
        // The second one too: the process above has waited for signals by then.
        let mut parent = bed.start("segv\nstay");
        let service = bed.wait_for(2)?;
        std::thread::sleep(Duration::from_millis(200));
        let blocked = until("the mask", || fs::read_to_string(bed.0.join("blocked")).ok())?;
        same("the signals that are blocked", blocked.as_str(), "")?;
        end(&mut parent, service).map(drop)
    }

    fn asked_itself(bed: &Bed) -> Result<(), String> {
        let mut parent = bed.start("stay\nstay");
        send(bed.wait_for(1)?, libc::SIGTERM);
        same("the code of the parent", code_of(&mut parent)?, 143)?;
        same("the starts", bed.starts().len(), 1)
    }

    fn no_parent(bed: &Bed) -> Result<(), String> {
        same("the code", code_of(&mut bed.start_with("stay", |command| command.env(VARIABLE, "1")))?, PARENT_GONE)?;
        same("the starts", bed.starts().len(), 0)
    }

    fn hangup(bed: &Bed) -> Result<(), String> {
        // SAFETY: between the split and the start of the program only this one call is made, and it is allowed there. A signal that is ignored stays so.
        let ignores = |command: &mut Command| unsafe {
            command.pre_exec(|| {
                libc::signal(libc::SIGHUP, libc::SIG_IGN);
                Ok(())
            });
        };
        let mut parent = bed.start_with("stay", |command| {
            ignores(command);
            command
        });
        let service = bed.wait_for(1)?;
        send(i32::try_from(parent.id()).expect("a number"), libc::SIGHUP);
        std::thread::sleep(Duration::from_millis(500));
        same("the parent lives", parent.try_wait().map_err(|error| error.to_string())?.is_none(), true)?;
        same("the service lives", lives(service), true)?;
        end(&mut parent, service).map(drop)
    }
}
