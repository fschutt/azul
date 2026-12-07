// A double click on Windows opens the window and no console beside it; the address of the editor is also
// said in the window when it cannot be opened (`editor`), so nothing is lost with the console.
#![cfg_attr(windows, windows_subsystem = "windows")]

use azul::prelude::*;

fn main() {
    azul_builder::run_app();
}
