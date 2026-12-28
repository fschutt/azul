//! What the window does when a job ends: which buttons come back, and what is read again.

use azul_appkit::azlin_config::{Channel, UpdatesSection};

use super::*;
use crate::{
    model::{sample_installed, Step},
    ws_flow::Flow,
    ws_updates::install_waits,
};

fn manager() -> Manager {
    Manager::for_test(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), UpdatesSection::default())
}

/// A window with an address to download the apps from. The install of the apps is only offered with such an address (`install_way`).
fn manager_that_fetches() -> Manager {
    let mut m = manager();
    m.updates = azul_appkit::azlin_config::AzlinConfig::parse(r#"{"updates": {"allow_unsigned": true, "manifest_url": "https://example.org/updates.json"}}"#).0.updates;
    m
}

/// A window whose install runs: the job is work, so the buttons wait.
fn installing() -> Manager {
    let mut m = manager();
    m.wizard.step = Step::Installing;
    m.busy = true;
    m
}

#[test]
fn an_install_that_ended_gives_the_buttons_back_and_reads_the_apps_beside_them() {
    let _words = crate::l10n::in_english();
    let mut m = installing();
    assert_eq!(job_finished(&mut m, JobKind::Work), After::Load);
    assert!(m.wizard.progress.finished && !m.busy, "Next on the last page and the buttons of Updates are free");
    // the read of the apps ends: it held nothing, and it is no second end of the install
    m.apps = sample_installed(1_800_000_000);
    assert_eq!(job_finished(&mut m, JobKind::Background), After::Nothing);
    assert!(!m.busy);
    assert_eq!(job_finished(&mut m, JobKind::Work), After::Redraw, "the next work is no install");
}

#[test]
fn a_job_that_runs_beside_the_others_takes_no_button_from_the_work_that_goes_on() {
    let _words = crate::l10n::in_english();
    let mut m = installing();
    m.polling = true;
    assert_eq!(job_finished(&mut m, JobKind::Background), After::Nothing);
    assert_eq!(job_finished(&mut m, JobKind::Requests), After::Nothing);
    assert!(m.busy && !m.polling && !m.wizard.progress.finished, "the install is still on its way");
}

#[test]
fn the_button_in_updates_shows_a_running_install_again_and_waits_for_other_work() {
    let _words = crate::l10n::in_english();
    let mut m = installing();
    m.apps = sample_installed(1_800_000_000);
    m.wizard.progress.done = 1;
    m.ws.flows.open(Flow::Apps);
    m.ws.flows.hide();
    crate::wizard::open(&mut m);
    assert!(m.ws.flows.shown() == Some(Flow::Apps) && m.wizard.progress.done == 1 && m.wizard.step == Step::Installing, "the same install, not a new one");
    assert!(!install_waits(&m), "it can be pressed while the install runs");
    m.wizard.progress.finished = true;
    assert!(install_waits(&m), "other work holds it");
    m.busy = false;
    assert!(!install_waits(&m));
}

#[test]
fn a_second_install_starts_with_the_channel_that_the_first_one_chose() {
    let _words = crate::l10n::in_english();
    let mut m = manager_that_fetches();
    crate::wizard::open(&mut m);
    assert_eq!((m.wizard.channel(), m.wizard.autoupdate()), (Channel::Stable, true), "nothing was chosen yet");
    m.updates.set_channel(None, Channel::Beta);
    m.updates.set_autoupdate(None, false);
    m.ws.flows.end(Flow::Apps);
    crate::wizard::open(&mut m);
    assert_eq!((m.wizard.channel(), m.wizard.autoupdate()), (Channel::Beta, false), "what was chosen in Updates");
    // the install starts with these two, and the window forgets what the start had read
    m.updates = UpdatesSection::default();
    crate::wizard::keep_choices(&mut m);
    let every = m.updates.policy_for("azmail");
    assert_eq!((every.channel, every.autoupdate), (Channel::Beta, false));
    m.ws.flows.end(Flow::Apps);
    crate::wizard::open(&mut m);
    assert_eq!((m.wizard.channel(), m.wizard.autoupdate()), (Channel::Beta, false), "the second install in the same session");
}
