//! AzCI binary entry point. All modules live in the `azci` library crate so nothing is compiled twice.

use std::process::ExitCode;

azlin_system_dll::own_imports!();

fn main() -> ExitCode {
    if let Err(error) = azlin_system_dll::system_folder_only() {
        eprintln!("azci: Windows refused to take its libraries from its own folder only (error {error})");
        return ExitCode::FAILURE;
    }
    // started as the Wasmer inside this program (`azci-wasmer`): the first thing, before the store is opened
    if azci::engine_embedded::is_engine_call(std::env::args_os().next().as_deref()) {
        return azci::engine_embedded::serve();
    }
    if azci::engine_embedded::is_run_call(std::env::args_os().nth(1).as_deref()) {
        return azci::engine_embedded::run_hidden();
    }
    // the process that copies the files of strangers: it opens nothing before its lock is closed
    if azci::file_worker::is_call(std::env::args_os().nth(1).as_deref()) {
        let words: Vec<std::ffi::OsString> = std::env::args_os().skip(2).collect();
        return azci::file_worker::serve(&words);
    }
    // the listener and the watcher keep running: what no service manager started gets a process above it that starts it again after a crash
    if azci::keeps_running(std::env::args_os().nth(1).as_deref(), std::env::args_os().nth(2).as_deref()) {
        if let azlin_service_parent::Part::Over(code) = azlin_service_parent::begin("AzCI", &azci::ASKS_FOR_A_START) {
            std::process::exit(code);
        }
    }
    // every file of AzCI is 0600 and every folder 0700, whatever the umask of the user; a program that does the work of the user gets
    // the umask of the user back (an AzCI that started this one has told it in the variable)
    let closed = azci::private::close_umask();
    let user = azci::private::user_umask(std::env::var(azci::private::UMASK_VARIABLE).ok().as_deref(), closed);
    std::env::set_var(azci::private::UMASK_VARIABLE, format!("{user:03o}"));
    let raw: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let (args, utf8) = azci::environment::arguments_of(&raw);
    // `RUSTC_WRAPPER=AzCI`: cargo starts `AzCI <rustc> <arguments>`. The wrapper asks the cache unless `AZCI_RUSTC_CACHE=off`, and with it off it
    // starts the compiler: a job that turns the cache off still has this program in RUSTC_WRAPPER. `AZCI_RUSTC_MEASURE=<file>` alone only measures
    if azci::rustc_cache::is_wrapper_call(&args) {
        // an argument with bytes outside UTF-8 (a file name in Latin-1) goes to the compiler as it is, and the cache is left out
        return ExitCode::from(if utf8 { azci::rustc_cache::wrapper(&args) } else { azci::rustc_cache::uncached(&raw) });
    }
    if !utf8 {
        eprintln!("AzCI: an argument has bytes outside UTF-8: they are read as the replacement character U+FFFD");
    }
    match azci::command(&args) {
        Ok(code) => ExitCode::from(code),
        Err(why) => {
            eprintln!("AzCI: {}", azci::terminal::plain(&why));
            ExitCode::from(2)
        }
    }
}
