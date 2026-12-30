//! The box of a CI job on a Mac: every step of the job runs in the one box that `mac_box.rs` makes, like the steps of a job on Linux in theirs
//! (`own_box.rs`).
//!
//! What is other than there: the job runs on the macOS of this Mac, whatever version its label names; there is no compile cache; and a program that a step
//! leaves running ends with that step.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use azlin_run_program::variables::Variables;

use crate::{
    fsio,
    mac_box::{not_set, Making, Sender, Stand, Trying, Watching},
    mac_profile::Net,
    mac_room,
    native_linux,
    own_box::{self, By, Needs, Outside, Rust, Step},
    own_end::{BoxEnd, Has, Limit, NoBox, NotStarted},
    own_limits::Limits,
};

const HAS_WAIT: Duration = Duration::from_secs(60);
/// The names under which rustup stands for the programs of a toolchain.
static OF_RUST: [&str; 8] = ["rustup", "cargo", "rustc", "rustdoc", "rustfmt", "cargo-fmt", "cargo-clippy", "clippy-driver"];

pub struct MacJob {
    stand: Stand,
    seen: PathBuf,
    /// Paths outside, and what they are called inside.
    names: Vec<(String, String)>,
    limits: Limits,
    began: Instant,
    store: PathBuf,
    /// The job by which its room on the disk is remembered.
    name: String,
    log: PathBuf,
    told: RefCell<Vec<String>>,
}

/// The port of the door, out of its address on this machine.
pub fn port_of(door: &str) -> Result<u16, NoBox> {
    door.rsplit(':').next().and_then(|port| port.parse().ok()).ok_or_else(|| NoBox::Made(format!("the door of the job has no port: {door}")))
}

impl MacJob {
    /// Makes the box of the job `name`. `door`: the address of its door, the only way out. `disk`: what its repository names in azci.json, in MB.
    ///
    /// # Errors
    ///
    /// This Mac runs no native jobs, or the box does not stand.
    pub fn start(outside: &Outside, needs: &Needs, name: &str, disk: Option<u64>, door: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<MacJob, NotStarted> {
        let (list, why) = native_linux::read(outside.store);
        if let Some(why) = why {
            return Err(NoBox::Made(format!("the list of this Mac is refused: {why}")).into());
        }
        if list.macos.is_none() {
            return Err(NoBox::NotAllowed.into());
        }
        let name = format!("{} {name}", outside.repo);
        let net = door.map_or(Ok(Net::Closed), |door| port_of(door).map(Net::Door))?;
        let need = mac_room::need(outside.store, &name, disk);
        let began = Instant::now();
        let objects = match outside.by {
            By::Person { repository, files, .. } => own_box::objects_of(repository, files),
            // it runs single commands, and on a Mac those do not run
            By::Member { .. } => return Err(NoBox::MacCommand.into()),
        };
        let making = Making { store: outside.store, files: outside.files, objects: &objects, net, limits: outside.limits, need, sender: Sender::Own(crate::native::said_for(&list, Some(outside.repo))), trying: Trying::No, stop: outside.stop };
        let stand = Stand::up(&making, say)?;
        if let Err(why) = crate::lock_told::Locks::native(outside.store).keep(outside.job) {
            say(&format!("the page of this job does not show its locks: {why}"));
        }
        match needs.rust {
            Rust::Asked => {
                let folder = outside.store.join(own_box::FOLDER);
                crate::private::make_folder(&folder).map_err(|e| fsio::io_error(&folder, &e))?;
                stand.puts(&own_box::bring_rustup(&folder)?, &OF_RUST)?;
            },
            Rust::NotAsked => {}
        }
        say(&format!("the job for {} runs in a box on the macOS of this Mac, made in {} s", needs.label, began.elapsed().as_secs()));
        let names = [(outside.files, stand.files()), (outside.temporary, stand.temp())].map(|(from, to)| (from.display().to_string(), to.display().to_string())).to_vec();
        Ok(MacJob { seen: stand.seen(), names, limits: making.limits, began: Instant::now(), store: outside.store.to_path_buf(), name, log: outside.job.join("log"), told: RefCell::default(), stand })
    }

    /// The step that runs `script` in bash in the folder of the files.
    pub fn step(&self, script: &str, variables: &[(String, String)]) -> Step {
        let variables = in_the_box(variables, &self.names, &self.seen, &self.stand.home());
        Step::of(variables.and_then(|variables| self.stand.command(&["/bin/bash", "-c", script], &variables)))
    }

    /// Runs a step for at most `limit`, less when the job has less time left.
    pub fn run(&self, step: Step, limit: Duration, started: &mut dyn FnMut(u32), cancelled: &dyn Fn() -> bool) -> BoxEnd {
        let left = Duration::from_secs(self.limits.minutes * 60).saturating_sub(self.began.elapsed());
        let time = if left < limit { (left, Limit::JobTime { minutes: self.limits.minutes }) } else { (limit, Limit::StepTime { seconds: limit.as_secs() }) };
        let mut watching = Watching { time, log: &self.log, stop: cancelled, started };
        match step.asked() {
            Ok(command) => self.stand.run(command, &mut watching, &mut self.told.borrow_mut()),
            Err(why) => NotStarted::NotAsked(why).into(),
        }
    }

    /// What the last steps left, in sentences for the log.
    pub fn take_told(&self) -> Vec<String> {
        std::mem::take(&mut self.told.borrow_mut())
    }

    pub fn has(&self, program: &str) -> Has {
        let mut step = self.step(&format!("command -v {} > /dev/null", crate::shell::quote(program)), &[]);
        step.command.stdout(Stdio::null()).stderr(Stdio::null());
        match self.run(step, HAS_WAIT, &mut |_| {}, &|| false) {
            BoxEnd::Passed => Has::Yes,
            BoxEnd::Code(code) if code == std::num::NonZeroU8::MIN => Has::No,
            end => Has::NotKnown(end),
        }
    }

    pub fn seen(&self) -> &Path {
        &self.seen
    }

    pub fn temporary(&self) -> PathBuf {
        self.stand.temp()
    }

    pub fn name_inside(&self, folder: &Path) -> Option<PathBuf> {
        self.names.iter().find_map(|(from, to)| folder.strip_prefix(from).ok().map(|below| Path::new(to).join(below)))
    }

    pub fn told(&self, name: &str, most: u64) -> String {
        // the job cannot write there
        fsio::read_text_capped(&self.seen.join(name), most).unwrap_or_default()
    }
}

impl Drop for MacJob {
    fn drop(&mut self) {
        if let Err(why) = mac_room::note(&self.store, &self.name, self.stand.grew()) {
            eprintln!("AzCI: what the job took of the disk is not noted: {why}");
        }
    }
}

/// The variables of a step with the paths of the box. Example: `RUNNER_TEMP` names a folder in the store of the person, and in the box the folder for
/// temporary files there. What azci makes for every program of a box (`PATH`, `HOME`) stays as it is there.
///
/// # Errors
///
/// A name or a value that the system does not take.
pub fn in_the_box(variables: &[(String, String)], names: &[(String, String)], seen: &Path, home: &Path) -> Result<Variables, String> {
    let seen = seen.display().to_string();
    let named = |value: &str| names.iter().fold(value.to_string(), |text, (from, to)| text.replace(from.as_str(), to));
    let mut out = Variables::none();
    let mut set = |name: &str, value: &str| out.set(name, value).map_err(|why| not_set(name, why));
    for (name, value) in variables {
        match name.as_str() {
            name if crate::mac_box::is_made_here(name) => {}
            // git of the job writes in the settings of its own home, and those of azci stand before them as the ones of the system
            "GIT_CONFIG_GLOBAL" if value.starts_with(&seen) => {
                set("GIT_CONFIG_SYSTEM", value)?;
                set("GIT_CONFIG_NOSYSTEM", "0")?;
            }
            "GH_CONFIG_DIR" => set(name, &home.join("gh").display().to_string())?,
            // the pool of processors of a run is a pipe outside
            "MAKEFLAGS" | "CARGO_MAKEFLAGS" => {}
            // one of this machine leads to a file that the job does not see
            "SSL_CERT_FILE" | "SSL_CERT_DIR" if !value.starts_with(&seen) => {}
            _ => set(name, &named(value))?,
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "mac_job_test.rs"]
mod tests;
