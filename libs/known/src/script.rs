//! Questions that a shell script answers on another machine, each with its exit code.
//!
//! A script starts with [`ASK`] and then calls `ask NAME PROGRAM...`. For each question the output has the lines the program printed and its
//! exit code, for example:
//!
//! ```text
//! AZ-SAID kernel 6.12.0
//! AZ-CODE kernel 0
//! ```
//!
//! [`Answers`] reads this output. A program that failed gives `NotKnown`, and so does a question without an `AZ-CODE` line, for example when
//! the connection broke. A program returns [`NOT_THERE`] to say that the thing does not exist.
//!
//! ```sh
//! certificate() { [ -f "$C" ] || return 44; openssl x509 -noout -enddate -in "$C"; }
//! ask kernel uname -r
//! ask certificate certificate
//! ```
//!
//! In a pipe only the exit code of the last program counts. To notice a failure of an earlier program, split the pipe in a function:
//! `LIST=$(apt list) || return; printf '%s\n' "$LIST" | grep -c .`

use crate::{Read, Why};

/// The exit code with which a program says that the thing does not exist.
pub const NOT_THERE: i32 = 44;

/// The shell function `ask NAME PROGRAM...` (POSIX). NAME consists of letters, digits and `-`. The program runs with an empty
/// standard input, and its standard error is discarded.
pub const ASK: &str = r#"ask() {
  ASKED=$1; shift
  if SAID=$("$@" </dev/null 2>/dev/null); then CODE=0; else CODE=$?; fi
  if [ -n "$SAID" ]; then printf '%s\n' "$SAID" | sed "s/^/AZ-SAID $ASKED /"; fi
  echo "AZ-CODE $ASKED $CODE"
}
"#;

/// The output of a script that asks with [`ASK`].
#[derive(Clone, Copy, Debug)]
pub struct Answers<'a> {
    output: &'a str,
}

impl<'a> Answers<'a> {
    #[must_use]
    pub fn of(output: &'a str) -> Answers<'a> {
        Answers { output }
    }

    /// The lines that the program of a question printed.
    pub fn lines(&self, name: &str) -> Read<Vec<&'a str>> {
        let mut said = Vec::new();
        for line in self.output.lines() {
            if let Some(value) = of_question(line, "AZ-SAID ", name) {
                said.push(value);
            } else if let Some(code) = of_question(line, "AZ-CODE ", name) {
                return match code.parse::<i32>() {
                    Ok(0) => Read::Known(said),
                    Ok(NOT_THERE) => Read::NotThere,
                    Ok(code) => Read::NotKnown(Why::Ended { code }),
                    Err(_) => Read::NotKnown(Why::Unreadable),
                };
            }
        }
        Read::NotKnown(Why::NoAnswer)
    }

    /// The answer of a question with exactly one line. Zero or several lines give [`Why::Unreadable`].
    pub fn line(&self, name: &str) -> Read<&'a str> {
        self.lines(name).and_then(|lines| match lines[..] {
            [line] => Read::Known(line),
            _ => Read::NotKnown(Why::Unreadable),
        })
    }

    /// The answer of a question with exactly one number.
    pub fn number(&self, name: &str) -> Read<u64> {
        self.line(name).and_then(|line| match line.trim().parse() {
            Ok(number) => Read::Known(number),
            Err(_) => Read::NotKnown(Why::Unreadable),
        })
    }
}

fn of_question<'a>(line: &'a str, mark: &str, name: &str) -> Option<&'a str> {
    line.strip_prefix(mark)?.strip_prefix(name)?.strip_prefix(' ')
}

#[cfg(test)]
#[path = "script_test.rs"]
mod script_test;
