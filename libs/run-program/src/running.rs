//! A program from its start to its end.

use std::{
    io,
    path::Path,
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

use crate::{
    pipes::{feed, hand_on, thread, LastWord, Reader},
    sys::{self, Life, Tree},
    End, Input, Left, Limits, NotStarted, Output, Printed, Ran, Run, Session, Stop, Stream, Time, Why,
};

/// How often a program is looked at while it runs: at first often, since most of them end soon.
const FIRST_LOOK: Duration = Duration::from_millis(1);
const LONGEST_LOOK: Duration = Duration::from_millis(20);

/// How long a program has to go after it was ended by force. One that waits for a broken disk takes longer.
const GONE_WITHIN: Duration = Duration::from_secs(2);

/// How long a file that is still being written is tried again. A program that was written a moment ago stays busy until a thread that forked in that
/// moment has started its own program.
const BUSY_FOR: Duration = Duration::from_secs(1);

/// A program that runs. When this value is dropped, the program ends with everything that it started.
pub struct Running {
    /// `None` after its end.
    child: Option<Child>,
    tree: Tree,
    input: Option<ChildStdin>,
    output: Option<ChildStdout>,
    error_output: Option<ChildStderr>,
    out: Option<Reader>,
    err: Option<Reader>,
    left: Left,
    last_word: LastWord,
    limits: Limits,
}

fn into(output: Output) -> (Stdio, Option<crate::Cap>) {
    match output {
        Output::Kept(cap) => (Stdio::piped(), Some(cap)),
        Output::Dropped => (Stdio::null(), None),
        Output::Read => (Stdio::piped(), None),
        Output::Ours => (Stdio::inherit(), None),
        Output::File(file) => (file.into(), None),
    }
}

/// Starts `command`, and says what is missing when that does not work.
fn spawn(command: &mut Command, name: &str, start: impl Fn(&mut Command) -> io::Result<(Child, Tree)>) -> Result<(Child, Tree), NotStarted> {
    let began = Instant::now();
    let error = loop {
        match start(command) {
            Ok(started) => return Ok(started),
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && began.elapsed() < BUSY_FOR => std::thread::sleep(LONGEST_LOOK),
            Err(e) => break e,
        }
    };
    let why = match error.kind() {
        _ if sys::is_for_another_machine(&error) => Why::OtherMachine,
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory if command.get_current_dir().is_some_and(|folder| !folder.is_dir()) => Why::NoFolder,
        io::ErrorKind::NotFound if Path::new(command.get_program()).exists() => Why::NoInterpreter,
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Why::NoSuchProgram,
        io::ErrorKind::PermissionDenied => Why::NotAllowed,
        io::ErrorKind::ExecutableFileBusy => Why::Busy,
        kind => Why::Other(kind),
    };
    Err(NotStarted { program: name.to_string(), why })
}

pub fn start(run: Run, life: Life) -> Result<Running, NotStarted> {
    let (mut command, name) = run.command()?;
    let not = |error: &io::Error| NotStarted { program: name.clone(), why: Why::Other(error.kind()) };
    let Run { input, out, err, heard, limits, pieces, session, left, .. } = run;
    let mut bytes = None;
    let life = if session == Session::Ours || matches!(input, Input::Ours) { Life::InOurSession } else { life };
    command.stdin(match input {
        Input::Closed => Stdio::null(),
        Input::Bytes(given) => {
            bytes = Some(given);
            Stdio::piped()
        }
        Input::File(file) => file.into(),
        Input::Written => Stdio::piped(),
        Input::Ours => Stdio::inherit(),
    });
    let ((out, keep_out), (err, keep_err)) = (into(out), into(err));
    command.stdout(if pieces.is_some() { Stdio::piped() } else { out }).stderr(err);
    let (child, tree) = spawn(&mut command, &name, |command| sys::start(command, life))?;
    // from here on every way out ends the program
    let nothing = (None, None, None);
    let mut running =
        Running { child: Some(child), tree, input: None, output: None, error_output: None, out: None, err: None, left, last_word: LastWord::new(), limits };
    let (input, out, err) = running.child.as_mut().map_or(nothing, |child| (child.stdin.take(), child.stdout.take(), child.stderr.take()));
    match (out, pieces, keep_out) {
        (Some(out), Some(give), _) => hand_on(out, give, running.last_word.clone()).map_err(|e| not(&e))?,
        (Some(out), None, Some(cap)) => running.out = Some(Reader::start(out, Stream::Out, cap, running.last_word.clone(), heard.clone()).map_err(|e| not(&e))?),
        (out, _, _) => running.output = out,
    }
    match (err, keep_err) {
        (Some(err), Some(cap)) => running.err = Some(Reader::start(err, Stream::Err, cap, running.last_word.clone(), heard).map_err(|e| not(&e))?),
        (err, _) => running.error_output = err,
    }
    match (input, bytes) {
        (Some(input), Some(bytes)) => feed(input, bytes).map_err(|e| not(&e))?,
        (input, _) => running.input = input,
    }
    Ok(running)
}

pub fn leave(run: Run, ended: impl FnOnce(End) + Send + 'static) -> Result<u32, NotStarted> {
    let (mut command, name) = run.command()?;
    let into = |output| match output {
        Output::File(file) => Stdio::from(file),
        Output::Kept(_) | Output::Dropped | Output::Read | Output::Ours => Stdio::null(),
    };
    command.stdin(Stdio::null()).stdout(into(run.out)).stderr(into(run.err));
    let (mut child, _) = spawn(&mut command, &name, sys::start_alone)?;
    let number = child.id();
    let waits = thread("program end").spawn(move || ended(child.wait().map_or_else(|e| End::NotKnown(e.kind()), End::of)));
    // without a thread nobody learns of the end; the program itself runs
    drop(waits);
    Ok(number)
}

impl Running {
    /// Its number, which is also that of its group on Unix.
    #[must_use]
    pub fn number(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// What the caller writes for it ([`Input::Written`]). Taking it out and dropping it closes the input.
    pub fn input(&mut self) -> &mut Option<ChildStdin> {
        &mut self.input
    }

    /// Its standard output ([`Output::Read`]). Take it out to read it on another thread. One that is still here at the wait is closed.
    pub fn output(&mut self) -> &mut Option<ChildStdout> {
        &mut self.output
    }

    /// The same for its error output.
    pub fn error_output(&mut self) -> &mut Option<ChildStderr> {
        &mut self.error_output
    }

    /// Whether it still runs. Its time limit ends it only while [`Running::wait`] is called.
    #[must_use]
    pub fn runs(&mut self) -> bool {
        self.child.as_mut().is_some_and(|child| matches!(sys::has_ended(child), Ok(false)))
    }

    /// Closes the input and waits for the end, within the limits.
    #[must_use]
    pub fn wait(self) -> Ran {
        self.wait_until(&|| Stop::GoOn)
    }

    /// As [`Running::wait`], and ends it as soon as `stop` says so.
    #[must_use]
    pub fn wait_until(mut self, stop: &dyn Fn() -> Stop) -> Ran {
        (self.input, self.output, self.error_output) = (None, None, None);
        let mut look = FIRST_LOOK;
        let end = loop {
            match self.child.as_mut().map(sys::has_ended) {
                Some(Ok(false)) => {}
                Some(Ok(true)) => break None,
                Some(Err(e)) => break Some(End::NotKnown(e.kind())),
                None => break Some(End::NotKnown(io::ErrorKind::NotFound)),
            }
            if stop() == Stop::Now {
                break Some(End::Stopped);
            }
            let left = match self.limits.time {
                Time::AtMost(limit) if self.last_word.since_start() >= limit => break Some(End::OverTime(limit)),
                Time::AtMost(limit) => limit.saturating_sub(self.last_word.since_start()),
                Time::NoLimit { .. } => LONGEST_LOOK,
            };
            if let Some(limit) = self.limits.quiet.filter(|limit| self.last_word.silence() >= *limit) {
                break Some(End::Quiet(limit));
            }
            if [&self.out, &self.err].into_iter().flatten().any(Reader::has_enough) {
                break Some(End::TooMuch);
            }
            std::thread::sleep(look.min(left));
            look = (look * 2).min(LONGEST_LOOK);
        };
        if matches!(end, Some(End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped)) {
            self.ask_to_end();
        }
        self.finish(end)
    }

    /// Ends it now: with SIGTERM, and with SIGKILL after [`Limits::grace`](crate::Limits::grace). On Windows by force at once.
    #[must_use]
    pub fn stop(self) -> Ran {
        self.wait_until(&|| Stop::Now)
    }

    /// Tells the whole tree to end, and gives its first process the time to do so.
    fn ask_to_end(&mut self) {
        let Some(child) = self.child.as_mut() else { return };
        if self.limits.grace.is_zero() || !self.tree.ask(child) {
            return;
        }
        let until = Instant::now() + self.limits.grace;
        while Instant::now() < until && matches!(sys::has_ended(child), Ok(false)) {
            std::thread::sleep(LONGEST_LOOK);
        }
    }

    /// Ends what is left of the tree, and collects. `end` is `None` when the program ended by itself.
    fn finish(mut self, end: Option<End>) -> Ran {
        let status = self.end_tree(if end.is_none() { self.left } else { Left::Ends });
        let until = Instant::now() + self.limits.drain;
        let take = |reader: Option<Reader>| reader.map_or_else(Printed::default, |reader| reader.take(until));
        let ends = [&self.out, &self.err].map(|reader| reader.as_ref().is_some_and(Reader::ends_over));
        let (out, err) = (take(self.out.take()), take(self.err.take()));
        // it can end by itself just before we stop it, and its output is over the cap all the same
        let too_much = ends[0] && out.is_cut() || ends[1] && err.is_cut();
        Ran { end: end.unwrap_or(if too_much { End::TooMuch } else { status }), out, err }
    }

    /// Ends the tree by force while the number of the first process is still taken, so that no other process can have it. Then waits for that process.
    /// With [`Left::Stays`] it has ended already, and the others are left alone.
    fn end_tree(&mut self, left: Left) -> End {
        let Some(mut child) = self.child.take() else { return End::NotKnown(io::ErrorKind::NotFound) };
        match left {
            Left::Ends => self.tree.end(&mut child),
            Left::Stays => self.tree.let_go(),
        }
        let until = Instant::now() + GONE_WITHIN;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return End::of(status),
                Ok(None) if Instant::now() < until => std::thread::sleep(FIRST_LOOK),
                Ok(None) => {
                    // the kernel holds it, for example at a disk that does not answer. A thread waits for it, so that nobody else does
                    drop(thread("program end").spawn(move || drop(child.wait())));
                    return End::NotKnown(io::ErrorKind::TimedOut);
                }
                Err(e) => return End::NotKnown(e.kind()),
            }
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.end_tree(Left::Ends);
    }
}
