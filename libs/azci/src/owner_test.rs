use std::fs;

use super::*;
use crate::scratch::Scratch;

/// A Windows of a build server gives what an administrator makes to the group of the administrators.
#[test]
fn what_this_user_makes_belongs_to_this_user_or_to_the_system() {
    let bed = Scratch::new(std::env::temp_dir().join(format!("azci-owner-{}", std::process::id())));
    fs::create_dir_all(&*bed).unwrap();
    let file = bed.join("file");
    fs::write(&file, "text").unwrap();
    #[cfg(windows)]
    let me = me().unwrap();
    // SAFETY: geteuid reads the user id of this process and always succeeds.
    #[cfg(unix)]
    let me = Account::user(unsafe { libc::geteuid() });
    for at in [bed.to_path_buf(), file] {
        let owner = of(&at).unwrap();
        assert!(owner == me || owner.is_of_the_system(), "{} belongs to {owner}, and this is {me}", at.display());
    }
    assert!(of(&bed.join("missing")).is_err());
}

#[test]
fn only_the_accounts_of_the_system_are_taken_for_it() {
    #[cfg(windows)]
    let (system, others) = (["S-1-5-18", "S-1-5-32-544"], ["S-1-5-21-1-2-3-500", "S-1-1-0", ""]);
    #[cfg(not(windows))]
    let (system, others) = (["0"], ["1000", "65534", ""]);
    assert!(system.iter().all(|name| Account::named(name).is_of_the_system()));
    assert!(!others.iter().any(|name| Account::named(name).is_of_the_system()));
}
