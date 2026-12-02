//! Where the platform backends are installed, pinned in source (the behaviour is `platform_backends_are_there_on_the_first_tick.rs`).
//!
//! A callback of the very first tick (the window's create callback, a timer) comes BEFORE the first layout pass. The backends the
//! widgets and dialogs look for (the microphone, the camera, the screen capture, the frame scaler, the phones' file picker, the map
//! tile fetcher, the video decoder) used to be installed IN that pass, so such a callback met none of them: the emulator proof's
//! `files.folder_grant` asked for a folder 315 ms after the start and was answered "cancelled" with nobody asked (run 46909837191).
//! Now `App::run` installs them all with the App's services, before any window, in ONE function, and the layout pass installs none.
//!
//! * the layout pass (`shell2/common/layout.rs`) names no installer and registers no backend;
//! * `App::start_app_services` calls the one installer;
//! * the one installer names every `ensure_*` installer of the `extra` modules (a new backend that is added to its module but not to
//!   the list is the bug again, found here).
//!
//!     CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/platform_backends_contract.rs -o /tmp/t && /tmp/t

use std::{
    fs,
    path::{Path, PathBuf},
};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Source without its `//` comments (a line of this file that names an installer in a comment is no call).
fn code(rel: &str) -> String {
    read(rel)
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The brace-balanced body after the first `signature`.
fn body<'a>(src: &'a str, signature: &str) -> &'a str {
    let start = src.find(signature).unwrap_or_else(|| panic!("no `{signature}`"));
    let open = start + src[start..].find('{').unwrap();
    let mut depth = 0;
    for (i, c) in src[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &src[open..open + i + 1];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced braces after `{signature}`");
}

/// The identifiers of `src` (letters, digits, underscores).
fn identifiers(src: &str) -> Vec<&str> {
    src.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect()
}

/// An identifier that installs or registers a platform backend: `ensure_*`, `install_*`, `register_*` or `set_*` naming a backend, a
/// resampler, a fetcher or a decoder.
fn is_backend_installer(name: &str) -> bool {
    let verb = ["ensure_", "install_", "register_", "set_"].iter().any(|v| name.starts_with(v));
    verb && ["backend", "resampler", "fetcher", "decoder"].iter().any(|k| name.contains(k))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The layout pass installs nothing.
///
/// Mutation: `crate::desktop::extra::camera::ensure_camera_backend();` (or any other installer) back in `regenerate_layout`, where
/// all seven stood.
#[test]
fn the_layout_pass_installs_no_backend() {
    let layout = code("dll/src/desktop/shell2/common/layout.rs");
    let hits: Vec<&str> = identifiers(&layout).into_iter().filter(|w| is_backend_installer(w)).collect();
    assert!(hits.is_empty(), "the layout pass names backend installers {hits:?}: they belong to App::start_app_services");
}

/// `App::run` installs them, with the App's services, before the first window.
///
/// Mutation: the call out of `start_app_services`.
#[test]
fn app_run_installs_every_backend_with_the_apps_services() {
    let app = code("dll/src/desktop/app.rs");
    let start = body(&app, "fn start_app_services");
    assert!(start.contains("extra::ensure_platform_backends()"), "start_app_services calls the one installer");
    // and that is before the run builds a window: `start_app_services` is called before `create_window` / the platform's `run`
    let run = body(&app, "pub fn run(&self, root_window: WindowCreateOptions)");
    let services_at = run.find("self.start_app_services()").expect("run starts the App's services");
    let first_window_at = ["run_platform", "shell2::run", "create_window", "Window::new", "windows.push"]
        .iter()
        .filter_map(|needle| run.find(needle))
        .min();
    if let Some(at) = first_window_at {
        assert!(services_at < at, "the services are started before the first window is made");
    }
}

/// Every installer of the `extra` modules is in the one installer.
///
/// Mutation: a new `pub fn ensure_<x>_backend()` in an `extra` module that `ensure_platform_backends` does not call.
#[test]
fn the_one_installer_names_every_installer_of_the_extra_modules() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("desktop").join("extra");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    let mut installers: Vec<String> = Vec::new();
    for file in &files {
        let text = fs::read_to_string(file).unwrap_or_default();
        for line in text.lines() {
            if let Some(rest) = line.trim_start().strip_prefix("pub fn ensure_") {
                let name = format!("ensure_{}", rest.split('(').next().unwrap_or(""));
                // an installer takes no argument: `ensure_started(channel)` and the permission helpers are not backends
                if is_backend_installer(&name) && rest.contains("()") && name != "ensure_platform_backends" {
                    installers.push(name);
                }
            }
        }
    }
    installers.sort();
    installers.dedup();
    assert!(installers.len() >= 7, "the scan finds the installers of the seven backends, not {installers:?}");
    let extra = code("dll/src/desktop/extra/mod.rs");
    let all = body(&extra, "pub fn ensure_platform_backends");
    for name in &installers {
        assert!(identifiers(all).contains(&name.as_str()), "`{name}` is an installer of an extra module that ensure_platform_backends does not call");
    }
}
