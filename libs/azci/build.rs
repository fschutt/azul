//! Names the commit of the build in `AZCI_COMMIT` when the build job did not set it: the commit that git reports for the
//! folder of the crate. A build outside a git checkout leaves it unset and the version line says `+gunknown`.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

fn main() {
    println!("cargo:rerun-if-env-changed=AZCI_COMMIT");
    if std::env::var("AZCI_COMMIT").is_ok_and(|set| !set.trim().is_empty()) {
        return;
    }
    let Some(commit) = git(&["rev-parse", "HEAD"]) else { return };
    // a new commit changes HEAD, or the file of the branch that HEAD names, or the packed list of branches
    let mut watched = vec!["HEAD".to_string(), "packed-refs".to_string()];
    watched.extend(git(&["symbolic-ref", "-q", "HEAD"]));
    for name in watched {
        if let Some(path) = git(&["rev-parse", "--git-path", &name]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    println!("cargo:rustc-env=AZCI_COMMIT={commit}");
}
