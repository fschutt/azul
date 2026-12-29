//! The two files on the boot partition that each server gets with another content: `node.json`, and the menu of the boot loader with its consoles.
//!
//! ```text
//! cmdline: console=ttyS0,115200 panic=10 init=/init azlin.slot=a          as the image brings it
//! cmdline: console=tty0 console=ttyS1,115200 panic=10 init=/init ...      for a server whose screen and second port are looked at
//! ```

use std::{collections::BTreeSet, fs::File};

use azlin_orders::Zeroizing;
use azlin_proto::node_json::{NodeJson, MOST};

use super::{
    disks::read_at,
    fat::{Fat, Piece},
    image::FIRST,
    table::Table,
};
use crate::{Console, Port, SettingsNo, Speed};

/// The partition of the image that has the boot loader and the settings.
const PARTITION: &str = azlin_proto::node_toml::labels::ESP;
const NODE: [&str; 2] = ["azlin", "node.json"];
const MENU: [&str; 3] = ["boot", "limine", "limine.conf"];
/// The image has two kernels, so that an update can go back, and each has its line in the menu.
const LINES: usize = 2;
/// A kernel takes more, and no server has them.
const CONSOLES_MOST: usize = 4;
/// `ttyS0` to `ttyS7`.
const PORTS: u8 = 8;

/// What will be written, and where: `(start, bytes)`. The bytes hold the join code.
pub struct Settings {
    pub writes: Vec<(u64, Zeroizing<Vec<u8>>)>,
}

/// `console=tty0 console=ttyS1,115200`
fn arguments(consoles: &[Console]) -> Result<String, SettingsNo> {
    let words = consoles
        .iter()
        .map(|console| match console {
            Console::Screen => Ok("console=tty0".to_string()),
            Console::Serial { port, speed } => {
                let (name, number) = match port {
                    Port::Pc(number) => ("ttyS", number),
                    Port::Arm(number) => ("ttyAMA", number),
                };
                let speed = match speed {
                    Speed::Baud9600 => 9_600,
                    Speed::Baud19200 => 19_200,
                    Speed::Baud38400 => 38_400,
                    Speed::Baud57600 => 57_600,
                    Speed::Baud115200 => 115_200,
                };
                if *number < PORTS {
                    Ok(format!("console={name}{number},{speed}"))
                } else {
                    Err(SettingsNo::Consoles)
                }
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let different = words.iter().collect::<BTreeSet<_>>().len();
    if words.is_empty() || words.len() > CONSOLES_MOST || different != words.len() {
        return Err(SettingsNo::Consoles);
    }
    Ok(words.join(" "))
}

/// The menu with other consoles, and as long as it was. `None` when it does not have the two lines, or gets too long.
fn menu(text: &str, consoles: &str) -> Option<Vec<u8>> {
    let mut changed = 0;
    let lines: Vec<String> = text
        .trim_end()
        .lines()
        .map(|line| {
            let Some((before, words)) = line
                .split_once("cmdline:")
                .filter(|(before, _)| before.trim().is_empty())
            else {
                return line.to_string();
            };
            changed += 1;
            let others: Vec<&str> = words
                .split_whitespace()
                .filter(|word| !word.starts_with("console="))
                .collect();
            format!("{before}cmdline: {consoles} {}", others.join(" "))
        })
        .collect();
    let mut menu = lines.join("\n").into_bytes();
    if changed != LINES || menu.len() >= text.len() {
        return None;
    }
    // empty lines at its end say nothing to the boot loader
    menu.resize(text.len(), b'\n');
    Some(menu)
}

/// The content of a file, cut as the file lies on the disk.
fn cut(pieces: &[Piece], bytes: &[u8]) -> Vec<(u64, Zeroizing<Vec<u8>>)> {
    let mut left = bytes;
    pieces
        .iter()
        .map(|(at, length)| {
            let (piece, rest) =
                left.split_at(usize::try_from(*length).unwrap_or(0).min(left.len()));
            left = rest;
            (*at, Zeroizing::new(piece.to_vec()))
        })
        .collect()
}

impl Settings {
    /// Finds both files on the disk, and makes their new content. Nothing is written yet.
    ///
    /// # Errors
    ///
    /// [`SettingsNo`].
    pub fn find(
        disk: &File,
        node: &NodeJson,
        consoles: &[Console],
    ) -> Result<Settings, SettingsNo> {
        let consoles = arguments(consoles)?;
        let node = node.to_file().map_err(|_| SettingsNo::TooLong)?;
        let first = read_at(disk, 0, FIRST as u64).map_err(|_| SettingsNo::NotRead)?;
        let (start, bytes) = Table::of(&first)
            .and_then(|table| table.partition(PARTITION))
            .ok_or(SettingsNo::NoPlace)?;
        let fat = Fat::at(disk, start, bytes).map_err(|_| SettingsNo::NoPlace)?;
        let most = MOST as u64;
        let (node_at, _) = fat.file(&NODE, most).map_err(|_| SettingsNo::NoPlace)?;
        let (menu_at, old) = fat.file(&MENU, most).map_err(|_| SettingsNo::NoPlace)?;
        let menu = std::str::from_utf8(&old)
            .ok()
            .and_then(|old| menu(old, &consoles))
            .ok_or(SettingsNo::NoPlace)?;
        let mut writes = cut(&node_at, &node);
        writes.extend(cut(&menu_at, &menu));
        Ok(Settings { writes })
    }
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod settings_test;
