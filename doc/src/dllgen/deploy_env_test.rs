// Tests of the programs that deploy.rs starts. This file is the body of the module `deploy_env_test`.

use super::*;

/// `npx` loads a program from a registry and runs it: the imprint of the environment is not for it.
#[test]
fn a_program_of_somebody_else_does_not_get_the_imprint() {
    let command = outside_program("npx", &["--yes".to_string()]);
    let secret = std::ffi::OsStr::new(crate::docgen::imprint::SECRET);
    assert!(command.get_envs().any(|(name, value)| name == secret && value.is_none()), "{SECRET} is handed on", SECRET = crate::docgen::imprint::SECRET);
    assert_eq!(command.get_args().count(), 1);
}
