//! The words of `azci` that a person reads before anything runs: the short help of a start in a terminal.

/// The short help of `azci` in a terminal. Without a display it ends with the line that says why no window opens.
#[cfg(feature = "gui")]
pub fn short_help(display: bool) -> String {
    let mut text = String::from(
        "azci runs shell commands as CI jobs inside Wasmer (WASIX).
azci gui opens the window.

  azci run -- '<cmd>'                runs a command as a job and prints its code
  azci status                        the jobs of this machine
  azci status CODE                   one job
  azci wait CODE                     waits for the job to end
  azci logs CODE                     the log of a job
  azci check FILE                    which jobs of a CI file azci can run
  azci help                          every command",
    );
    if !display {
        text.push_str("\n\n");
        text.push_str(azlin_start_mode::NO_DISPLAY);
    }
    text
}

#[cfg(all(test, feature = "gui"))]
#[path = "help_test.rs"]
mod tests;
