//! The usage text of AzWorkspace for `-h` and `--help`: azlin-appkit's, then the switch of AzWorkspace itself. The switch is one row of
//! one table, and the usage is written from that table. No window.

use azul_appkit::{args::help, AppSpec};

use crate::ws_mail_cli::{COMMANDS, OPTIONS};

/// A switch of AzWorkspace itself: what the user types, what the value is called, and what the switch does in one sentence.
pub struct OwnSwitch {
    pub flag: &'static str,
    pub value: &'static str,
    pub help: &'static str,
}

/// The switches of AzWorkspace itself, besides azlin-appkit's. `model::split_switches` takes each of them out of the arguments.
pub static OWN_SWITCHES: [OwnSwitch; 4] = [
    OwnSwitch {
        flag: "--apply",
        value: "<APP>",
        help: "Installs the update that the app APP staged once the app has quit, and starts the app again (APP is the key of the app, such as azwriter)",
    },
    OwnSwitch { flag: "--deploy", value: "<FOLDER>", help: "Opens the form that deploys the website in FOLDER" },
    OwnSwitch { flag: "--rollout", value: "<FOLDER>", help: "Opens the same form, and then the one that rolls the new version out to a share of the visitors" },
    OwnSwitch { flag: "--ci", value: "<FOLDER>", help: "Shows the CI jobs in FOLDER" },
];

/// The heading over the switches of AzWorkspace itself.
pub static OWN_HEADING: &str = "AZWORKSPACE:";

/// A command of AzWorkspace that runs without a window.
pub struct OwnCommand {
    pub verb: &'static str,
    pub help: &'static str,
}

/// The heading over the commands.
pub static COMMANDS_HEADING: &str = "COMMANDS:";

/// The lines of the commands, and under them what follows either one.
fn command_lines() -> Vec<String> {
    let mut lines: Vec<String> = COMMANDS.iter().map(|c| format!("    {:<25}{}", c.verb, c.help)).collect();
    lines.push(format!("    {:<25}{OPTIONS}", "with"));
    lines
}

/// The lines of the switches of AzWorkspace itself, one on each line, in the columns of azlin-appkit's text.
pub fn own_lines() -> Vec<String> {
    OWN_SWITCHES.iter().map(|s| format!("    {:<25}{}", format!("{} {}", s.flag, s.value), s.help)).collect()
}

/// The usage text: azlin-appkit's, then the switches of AzWorkspace itself and its commands.
#[must_use]
pub fn usage(spec: &AppSpec) -> String {
    format!("{}\n{OWN_HEADING}\n{}\n{COMMANDS_HEADING}\n{}", help(spec), own_lines().join("\n"), command_lines().join("\n"))
}

#[cfg(test)]
#[path = "usage_test.rs"]
mod tests;
