//! The daily jobs on the computer of the operator: `cert schedule` and `backup schedule` write their files, and launchd or systemd starts them.
//!
//! No shell is part of a job. launchd gets the words of a command one by one. systemd splits its line itself, and by its own rules ([`exec_line`]).

use serde::Serialize;

/// The files of a job: `(file name, contents)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScheduleFiles {
    /// In `~/Library/LaunchAgents` (macOS), one for each command.
    pub launchd: Vec<(String, String)>,
    /// In `~/.config/systemd/user` (Linux): the service with all commands, and its timer.
    pub systemd_service: (String, String),
    pub systemd_timer: (String, String),
}

/// `azctl` and the words of one of its commands.
pub fn command(azctl: &[String], words: &[&str]) -> Vec<String> {
    azctl.iter().cloned().chain(words.iter().map(|word| (*word).to_string())).collect()
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The launchd agent `label`: runs `command` every day at `at` (hour, minute), and what it prints goes into the file `log`.
pub fn agent(label: &str, command: &[String], (hour, minute): (u8, u8), log: &str) -> (String, String) {
    let words: String = command.iter().map(|word| format!("    <string>{}</string>\n", xml(word))).collect();
    let log = xml(log);
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
{words}  </array>
  <key>StartCalendarInterval</key>
  <dict>
    <key>Hour</key>
    <integer>{hour}</integer>
    <key>Minute</key>
    <integer>{minute}</integer>
  </dict>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#
    );
    (format!("{label}.plist"), plist)
}

/// The line that loads the agents, for the person to run.
pub fn load_agents(dir: &str, agents: &[(String, String)]) -> String {
    let files: String = agents.iter().map(|(name, _)| format!(" {dir}/{name}")).collect();
    format!("launchctl bootstrap gui/$(id -u){files}")
}

/// The line that starts the timer, for the person to run.
pub fn load_timer(timer: &str) -> String {
    format!("systemctl --user daemon-reload && systemctl --user enable --now {timer}")
}

/// `command` as systemd reads it behind `ExecStart=`: each word between double quotes. `%` begins a value there and is written twice. So is `$`, but not
/// in the path of the program, where systemd takes it as it is.
pub fn exec_line(command: &[String]) -> String {
    let word = |(at, word): (usize, &String)| {
        let word = word.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%");
        format!("\"{}\"", if at == 0 { word } else { word.replace('$', "$$") })
    };
    command.iter().enumerate().map(word).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
#[path = "daily_test.rs"]
mod tests;
