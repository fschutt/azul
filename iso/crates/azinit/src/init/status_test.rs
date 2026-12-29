//! Which step the screen names in each state of the start.

use super::*;

/// A boot as init goes through it, from the first line to the end: between two calls of init that set
/// something, the screen never names a step that is over or one that has not begun.
#[test]
fn the_screen_names_the_step_that_init_is_at() {
    use Phase as P;
    use Settings::{LookedFor, Read, Unreadable};
    let (new, old) = (Served::NotYet, Served::Before);
    for (phase, settings, served, want) in [
        (P::Kernel, LookedFor, new, Step::Starting),
        (P::Config, LookedFor, new, Step::WaitingForSettings),
        // node.toml is there, and init asks for an address or sets the one of node.toml
        (P::Config, Read, new, Step::Network),
        (P::Kernel, Read, new, Step::Network),
        (P::Net, Read, new, Step::DisksAndClock),
        (P::Time, Read, new, Step::DisksAndClock),
        (P::Disks, Read, new, Step::DisksAndClock),
        (P::S3dStarted, Read, new, Step::StorageStarting),
        (P::Serving, Read, old, Step::Running),
        // the health poller takes the phase back when s3d stops answering
        (P::S3dStarted, Read, old, Step::NotAnswering),
        (P::Stopping, Read, old, Step::Stopping),
        // a node.toml that does not parse: every phase after it says so, as s3d is not started
        (P::Config, Unreadable, new, Step::SettingsUnreadable),
        (P::Disks, Unreadable, new, Step::SettingsUnreadable),
        (P::Stopping, Unreadable, new, Step::Stopping),
        // the wait for node.toml is given up with a restart
        (P::Stopping, LookedFor, new, Step::Stopping),
    ] {
        assert_eq!(
            step(phase, settings, served),
            want,
            "{phase:?} {settings:?} {served:?}"
        );
    }
}

/// The words of the phases are read by other programs and are in the rows of old boots: they stay.
#[test]
fn the_phases_keep_their_words() {
    let words = [
        (KERNEL, "kernel"),
        (CONFIG, "waiting-for-node-toml"),
        (NET, "net"),
        (TIME, "time"),
        (DISKS, "disks"),
        (S3D_STARTED, "s3d-started"),
        (SERVING, "serving"),
        (STOPPING, "stopping"),
    ];
    for (phase, word) in words {
        assert_eq!(phase.word(), word);
    }
}
