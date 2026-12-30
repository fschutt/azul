//! Starts the Chrome that draws the reference pictures. It always runs in its own sandbox, with a fresh profile that only this user can read. The
//! Chrome that stays open for all pages takes its orders through a pipe: a port on 127.0.0.1 would take them from every user of the machine.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::ChildStdin,
    sync::mpsc,
    time::{Duration, Instant},
};

use azlin_run_program::{
    find, Cap, Env, Input, Output, Places, Program, Rest, Run, Running, Stream, Time, DESKTOP,
    SYSTEM,
};
use tempfile::TempDir;

/// The most that is read of a page that Chrome prints; the pages of the tests have a few kilobytes.
const DOM_BYTES: usize = 64 << 20;
/// How much of its messages is kept for an error of ours.
const WORDS_BYTES: usize = 64 << 10;

/// What every start has. A page that is taller than the window otherwise grows a scrollbar in the picture: a strip of 15 px over the whole height that
/// azul never paints (16,200 px of difference on grid-alignment-001 alone).
const SHARED: [&str; 6] = [
    "--headless",
    "--hide-scrollbars",
    "--disable-gpu",
    "--disable-dev-shm-usage",
    "--disable-dbus",
    "--disable-features=dbus",
];

/// Chrome reads its orders from the file 3 and writes the answers into the file 4. `sh` moves our two pipes there and then becomes Chrome.
const ONTO_3_AND_4: &str = r#"exec "$0" "$@" 3<&0 4>&1 </dev/null >/dev/null"#;

/// What Chrome gets of our environment: the folders, the screen and the settings of the fonts. A token of a CI job stays here.
fn variables() -> Env {
    Env::ours(&[
        SYSTEM,
        DESKTOP,
        &["FONTCONFIG_FILE", "FONTCONFIG_PATH", "LD_LIBRARY_PATH"],
    ])
}

/// A new folder in `temp_dir` with a name that nobody can guess, which only this user can open. It goes away with the value.
pub(super) fn own_folder(temp_dir: &Path) -> Result<TempDir, String> {
    let mut folder = tempfile::Builder::new();
    folder.prefix("azul-chrome-");
    #[cfg(unix)]
    folder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    folder
        .tempdir_in(temp_dir)
        .map_err(|e| format!("a folder in {}: {e}", temp_dir.display()))
}

/// The words after the name of the program.
pub(super) fn words(profile: &Path, more: &[&str]) -> Vec<String> {
    let mut all: Vec<String> = SHARED.iter().map(ToString::to_string).collect();
    all.push(format!("--user-data-dir={}", profile.display()));
    all.extend(more.iter().map(ToString::to_string));
    all
}

/// Why Chrome did not do it. Without a sandbox it does not start, and then the way out is said too.
pub(super) fn refusal(end: &str, said: &str) -> String {
    let no_sandbox = said.contains("No usable sandbox")
        || said.contains("without --no-sandbox is not supported");
    let way_out = if no_sandbox {
        "\nChrome needs its sandbox here. Do not start it as root. On an Ubuntu from 24.04 on, install Chrome from its package, or run \
         `sudo sysctl kernel.apparmor_restrict_unprivileged_userns=0`."
    } else {
        ""
    };
    format!("Chrome {end}: {}{way_out}", said.trim())
}

/// Starts Chrome for one page and gives what it prints.
pub(super) fn once(
    chrome_path: &str,
    more: &[&str],
    limit: Duration,
    temp_dir: &Path,
) -> Result<String, String> {
    let profile = own_folder(temp_dir)?;
    let ran = Run::new(
        Program::named(chrome_path),
        words(profile.path(), more),
        variables(),
        Time::AtMost(limit),
    )
    .out(Output::Kept(Cap::first(DOM_BYTES)))
    .err(Output::Kept(Cap::last(WORDS_BYTES)))
    .run()
    .map_err(|e| e.to_string())?;
    if !ran.went_well() {
        return Err(refusal(&ran.end.to_string(), &ran.err.text()));
    }
    match ran.out.rest {
        Rest::Complete | Rest::StillOpen { dropped: 0 } => Ok(ran.out.text().into_owned()),
        Rest::Dropped(_) | Rest::StillOpen { .. } => {
            Err(format!("the page is larger than {DOM_BYTES} bytes"))
        }
        Rest::Broken(why) => Err(format!("read output: {why}")),
    }
}

/// What Chrome says on its two outputs, in the pieces in which it arrives.
type Pieces = mpsc::Receiver<(Stream, Vec<u8>)>;

/// The answers of a Chrome that stays open. Each one is JSON with a zero byte behind it.
pub(super) struct Answers {
    pieces: Pieces,
    /// What came and was not yet given out.
    came: Vec<u8>,
    /// So many bytes of `came` hold no zero.
    looked_at: usize,
    /// The last of its messages.
    said: Vec<u8>,
}

impl Answers {
    pub(super) fn new(pieces: Pieces) -> Answers {
        Answers {
            pieces,
            came: Vec::new(),
            looked_at: 0,
            said: Vec::new(),
        }
    }

    /// The next answer, or `None` when there was none for so long.
    pub(super) fn next(&mut self, wait: Duration) -> Result<Option<serde_json::Value>, String> {
        let until = Instant::now() + wait;
        loop {
            if let Some(answer) = self.whole() {
                return serde_json::from_slice(&answer)
                    .map(Some)
                    .map_err(|e| format!("an answer of Chrome is no JSON: {e}"));
            }
            match self
                .pieces
                .recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                Ok((Stream::Out, piece)) => self.came.extend(piece),
                Ok((Stream::Err, piece)) => {
                    self.said.extend(piece);
                    let over = self.said.len().saturating_sub(WORDS_BYTES);
                    self.said.drain(..over);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(None),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(self.ended()),
            }
        }
    }

    /// Takes the first answer out that is there with its zero.
    fn whole(&mut self) -> Option<Vec<u8>> {
        let Some(more) = self.came[self.looked_at..].iter().position(|b| *b == 0) else {
            self.looked_at = self.came.len();
            return None;
        };
        let end = self.looked_at + more;
        let rest = self.came.split_off(end + 1);
        let mut answer = std::mem::replace(&mut self.came, rest);
        answer.truncate(end);
        self.looked_at = 0;
        Some(answer)
    }

    fn ended(&self) -> String {
        refusal("ended", &String::from_utf8_lossy(&self.said))
    }
}

/// A Chrome that stays open, and the pipe to it.
pub(super) struct Open {
    orders: ChildStdin,
    answers: Answers,
    // Chrome first, then the folder of its profile: they are dropped in this order.
    chrome: Running,
    _profile: TempDir,
}

impl Open {
    pub(super) fn start(chrome_path: &str, temp_dir: &Path) -> Result<Open, String> {
        if cfg!(windows) {
            return Err("on Windows a Chrome is started for each page".to_string());
        }
        let profile = own_folder(temp_dir)?;
        let (tell, pieces) = mpsc::channel();
        let mut all = vec![
            "-c".to_string(),
            ONTO_3_AND_4.to_string(),
            file(chrome_path)?.display().to_string(),
        ];
        all.extend(words(
            profile.path(),
            &[
                "--remote-debugging-pipe",
                "--disable-extensions",
                "--disable-background-networking",
                "--disable-sync",
                "--no-first-run",
                "about:blank",
            ],
        ));
        let mut chrome = Run::new(
            Program::file("/bin/sh"),
            all,
            variables(),
            Time::NoLimit {
                because: "one Chrome draws the pages of all tests, and it ends with this value",
            },
        )
        .input(Input::Written)
        .out(Output::Kept(Cap::first(0)))
        .err(Output::Kept(Cap::first(0)))
        .heard(move |stream, piece| {
            let _ = tell.send((stream, piece.to_vec())); // drop: the value is gone, and Chrome ends with it
        })
        .start()
        .map_err(|e| e.to_string())?;
        let orders = chrome
            .input()
            .take()
            .ok_or("Chrome has no pipe for its orders")?;
        Ok(Open {
            orders,
            answers: Answers::new(pieces),
            chrome,
            _profile: profile,
        })
    }

    pub(super) fn order(&mut self, order: &serde_json::Value) -> Result<(), String> {
        let mut bytes = order.to_string().into_bytes();
        bytes.push(0);
        self.orders
            .write_all(&bytes)
            .and_then(|()| self.orders.flush())
            .map_err(|e| format!("Chrome takes no order: {e}"))
    }

    /// The next message, or `None` when Chrome said nothing for a second. A page whose script never ends keeps Chrome silent; whoever waits for an answer
    /// looks at the clock then.
    pub(super) fn next(&mut self) -> Result<Option<serde_json::Value>, String> {
        // asked before the wait: what Chrome printed before its end is still read
        let runs = self.runs();
        match self.answers.next(Duration::from_secs(1))? {
            None if !runs => Err(self.answers.ended()),
            answer => Ok(answer),
        }
    }

    pub(super) fn runs(&mut self) -> bool {
        self.chrome.runs()
    }
}

/// The file of the program. A Chrome that is missing is told here: `sh` would only end.
fn file(chrome_path: &str) -> Result<PathBuf, String> {
    match Program::named(chrome_path) {
        Program::File(path) => Ok(path),
        Program::OnPath(name) | Program::Usual(name) => {
            find(&name, Places::Path).map_err(|_| format!("{name} is not on this machine"))
        }
    }
}

#[cfg(test)]
#[path = "chrome_test.rs"]
mod tests;
