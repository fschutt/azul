#[path = "../../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{path::PathBuf, process::Command};

use azul_storage::testing::TempDir;

use super::*;

#[test]
fn the_client_has_one_name_for_its_text_and_every_older_name_leads_to_it() {
    let own = path();
    assert_eq!(asked(&own), Asked::Current);
    assert_eq!(asked("/_azl/client.js"), Asked::Moved(own.clone()));
    assert_eq!(asked("/_azl/client.0123456789abcdef.js"), Asked::Moved(own));
    for other in ["/_azl/clientx.js", "/_azl/client..js", "/_azl/client.zz.js", "/_azl/client.0123456789abcdef.css", "/client.js", "/_azl/client./../x.js"] {
        assert_eq!(asked(other), Asked::Other, "{other}");
    }
    assert!(!SOURCE.contains("eval(") && !SOURCE.contains("innerHTML"));
}

/// The script of the sign-in as this file needs it to be: it adds its names to `window.azl` and takes none away.
static SIGN_IN: &str = r#"(() => {
  const token = async () => (await (await window.fetch('/_azl/auth/token', { method: 'POST', headers: {} })).json());
  Object.assign(window.azl || (window.azl = {}), {
    async user() { return { signedIn: true, name: (await token()).name }; },
    async signIn() {}, async signOut() {}, account() {},
    async fetch(path, init) {
      const headers = new Headers(init.headers);
      headers.set('Authorization', 'Bearer ' + (await token()).token);
      return window.fetch(new URL(path, location.href), { ...init, headers });
    },
  });
})();"#;

/// One object for two scripts, whichever comes first, and each works alone. The sign-in is the one of `visitor/azl.js` when this tree has
/// it, else the one above, which is the agreement of the two.
#[test]
fn the_client_and_the_sign_in_share_one_object_in_either_order() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let dir = TempDir::new("client");
    let agreed = dir.path().join("azl.js");
    std::fs::write(&agreed, SIGN_IN).unwrap();
    let real = source.join("visitor/azl.js");
    let sign_in = if real.is_file() { real } else { agreed };
    let client = source.join("relay/client.js");
    let node = std::env::var_os("AZL_TEST_NODE").unwrap_or_else(|| "node".into());
    for scripts in [vec![&client], vec![&client, &sign_in], vec![&sign_in, &client]] {
        let done = match Command::new(&node).arg(source.join("relay/client_page_test.js")).args(&scripts).output() {
            Ok(done) => done,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                leave_out(Needs::Node, "it does not start; AZL_TEST_NODE names another one");
                return;
            }
            Err(error) => panic!("{error}"),
        };
        assert!(done.status.success(), "{scripts:?}: {}", String::from_utf8_lossy(&done.stderr));
        assert_eq!(String::from_utf8_lossy(&done.stdout).trim(), format!("ok {}", scripts.len()));
    }
}
