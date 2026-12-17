//! The usage text of AzSetup for `-h` and `--help`: the kit's, then AzSetup's own switches (`--frame` and `--step`). No window.

use azul_appkit::{args::help, AppSpec};

/// The heading over the switches of AzSetup itself.
pub static OWN_HEADING: &str = "AZSETUP:";

/// AzSetup's own switches, one on each line.
pub static OWN_HELP: &str = concat!(
    "    --frame <NAME>           installer | rail | side: how the wizard frames its pages (installer: the side panel on welcome and finish and the banner between; rail: the steps rail on every page; side: the side panel on every page)\n",
    "    --step <N>               The wizard step to open on as a number, 0 for the welcome page (the same as --screen with the name of the step)\n",
);

/// The usage text: the kit's, then AzSetup's own switches.
#[must_use]
pub fn usage(spec: &AppSpec) -> String {
    format!("{}\n{OWN_HEADING}\n{OWN_HELP}", help(spec))
}

#[cfg(test)]
#[path = "usage_test.rs"]
mod tests;
