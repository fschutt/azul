//! The one place where the lifter comes in: the code of the callbacks and layouts of the app as WebAssembly, with the engine that runs it.
//!
//! It is not here yet, so [`lift`] gives nothing back: the pages, their styles, the pictures and the links work, and each control whose
//! callback would run in the browser is listed. When it is here, only this function changes: the files get the roles `runtime`, `layout`,
//! `callback`, `shard` and `loader`, those of Azul lie in `FRAMEWORK_DIR`, and the callbacks that are in them leave the list.

use azlin_sdt::appdesc::{AppFile, RuntimeDesc};
use azul_core::{callbacks::LayoutCallback, refany::RefAny};

/// What is to run in the browser.
pub struct Wanted<'a> {
    pub app_data: &'a RefAny,
    /// The layout of each route: its pattern and the callback.
    pub layouts: &'a [(String, LayoutCallback)],
    /// The addresses of the callbacks of all controls, each once.
    pub callbacks: &'a [usize],
}

/// What the lifter made.
#[derive(Default)]
pub struct Lifted {
    pub files: Vec<AppFile>,
    pub runtimes: Vec<RuntimeDesc>,
    /// The pattern of a route and the id of its runtime row.
    pub layouts: Vec<(String, String)>,
    /// The callbacks that are in the files.
    pub callbacks: Vec<usize>,
    /// What goes into the head of every page (the loader), without an inline script.
    pub head: String,
}

/// Lifts the code of the app.
#[must_use]
pub fn lift(_wanted: &Wanted<'_>) -> Lifted {
    Lifted::default()
}
