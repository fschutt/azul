//! Starts the file picker that another program registered (AzDrive's), and reads its answer.
//!
//! The picker gets the request as one line on stdin and prints its answer as one line on stdout. It runs as long as the person looks
//! for the file, so it has no time limit. It ends when the request is gone, for example with its window.

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{mpsc, Arc, Mutex, PoisonError},
};

use azul_layout::desktop::file_picker::{parse_answer, PendingPick, PickAnswer, PickRequest, Registration, ANSWER_PREFIX};

/// Takes the picker out of the place where both ends of a request look for it: the thread that reads the answer, and the request that ends.
fn take(child: &Mutex<Option<Child>>) -> Option<Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// Starts the picker of `registration` for `request`.
pub fn ask(registration: &Registration, request: &PickRequest) -> PendingPick {
    let started = Command::new(&registration.exec)
        .args(&registration.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn();
    let mut child = match started {
        Ok(child) => child,
        Err(why) => {
            return PendingPick::answered(PickAnswer::Unusable(format!(
                "{} did not start: {why}",
                registration.exec.display()
            )))
        }
    };
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let child = Arc::new(Mutex::new(Some(child)));
    let (sender, answer) = mpsc::channel();
    let (line, provider, reads) = (request.line(), registration.provider.clone(), Arc::clone(&child));
    let thread = std::thread::Builder::new()
        .name("azul-file-picker".to_string())
        .spawn(move || {
            let answer = converse(stdin, stdout, &line, &provider);
            // The picker has answered, so the request no longer ends it: it closes its window by itself, and this thread waits for that.
            let child = take(&reads);
            drop(sender.send(answer));
            if let Some(mut child) = child {
                drop(child.wait());
            }
        });
    let end = move || {
        if let Some(mut child) = take(&child) {
            drop(child.kill());
            drop(child.wait());
        }
    };
    if let Err(why) = thread {
        end();
        return PendingPick::answered(PickAnswer::Unusable(format!("no thread for the picker: {why}")));
    }
    PendingPick::new(answer, end)
}

/// Writes the request and reads until the answer line, or until the picker closes its output.
fn converse(stdin: Option<ChildStdin>, stdout: Option<ChildStdout>, line: &str, provider: &str) -> PickAnswer {
    if let Some(mut stdin) = stdin {
        // A picker may answer without reading the request; the broken pipe of that is no failure.
        drop(writeln!(stdin, "{line}"));
    }
    let Some(stdout) = stdout else {
        return PickAnswer::Unusable(format!("{provider}: no output"));
    };
    for text in BufReader::new(stdout).lines() {
        let Ok(text) = text else { break };
        if let Some(json) = text.strip_prefix(ANSWER_PREFIX) {
            return parse_answer(json);
        }
    }
    PickAnswer::Unusable(format!("{provider} ended without an answer"))
}

#[cfg(all(test, unix))]
#[path = "registered_test.rs"]
mod registered_test;
