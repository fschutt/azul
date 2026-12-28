//! The form of the questions a script asks on another machine.
//!
//! A script starts with [`ASK`] and asks with `ask NAME PROGRAM...`. Each question prints the lines of its value and then, always, the exit code
//! of its program. So a program that failed is told from one that had nothing to say, and a question that was never reached has no end.
//! A program that finds that the thing does not exist ends with [`NOT_THERE`].
//!
//! ```sh
//! certificate() { [ -f "$C" ] || return 44; openssl x509 -noout -enddate -in "$C"; }
//! ask kernel uname -r
//! ask certificate certificate
//! ```
//!
//! A pipe hides the code of all but its last program. A question that needs one takes the parts apart in a function:
//! `LIST=$(apt list) || return; printf '%s\n' "$LIST" | grep -c .`

use crate::{Read, Why};

/// The exit code of a question about something that does not exist.
pub const NOT_THERE: i32 = 44;

/// The shell function `ask NAME PROGRAM...` (POSIX). NAME is letters, digits and `-`. The program has no input, and what it says on the
/// second channel is not a part of the answer.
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

    /// The lines of the value of a question.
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

    /// The value of a question that has one line. None at all, or more than one, is not what was asked for.
    pub fn line(&self, name: &str) -> Read<&'a str> {
        self.lines(name).and_then(|lines| match lines[..] {
            [line] => Read::Known(line),
            _ => Read::NotKnown(Why::Unreadable),
        })
    }

    /// The value of a question that has one number.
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
