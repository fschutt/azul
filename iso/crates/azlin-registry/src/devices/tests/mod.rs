//! The tests of the devices. Who lets a device in, who takes it out and how long it waits is tested where it is decided: in the
//! library of the team log, and in `dispatch/team_log`.
//!
//! | file | what |
//! |---|---|
//! | `enroll_tests` | a new device asks: who may, how often, and what a second question changes |
//! | `revoke_tests` | a person is taken out with all devices |
//! | `sweeps_tests` | devices that nobody let in, and revocations that nobody can ask for any more |
//! | `plumbing_tests` | two servers end alike, a store that fails, the words of the refusals, what the rows may hold |

mod enroll_tests;
mod plumbing_tests;
mod revoke_tests;
mod support;
mod sweeps_tests;
