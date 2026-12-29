use super::*;

/// The folder of azctl and the folder of the home are values, and both ways to start a job read some signs in a way of their own.
fn hostile() -> Vec<String> {
    command(&["/opt/a'b \"c\" $(touch HOSTILE); %h/azctl".to_string()], &["cert", "$HOME"])
}

#[test]
fn launchd_gets_each_word_by_itself_and_no_shell() {
    let (name, plist) = agent("io.azlin.x", &hostile(), (4, 17), "/logs/<a>.log");
    assert_eq!(name, "io.azlin.x.plist");
    assert!(!plist.contains("/bin/sh") && !plist.contains("<string>-c</string>"), "{plist}");
    assert!(
        plist.contains("  <array>\n    <string>/opt/a'b \"c\" $(touch HOSTILE); %h/azctl</string>\n    <string>cert</string>\n    <string>$HOME</string>\n  </array>"),
        "{plist}"
    );
    assert!(plist.contains("<string>/logs/&lt;a&gt;.log</string>") && plist.contains("<integer>17</integer>"), "{plist}");
}

#[test]
fn systemd_reads_no_sign_of_a_word_as_its_own() {
    assert_eq!(exec_line(&hostile()), r#""/opt/a'b \"c\" $(touch HOSTILE); %%h/azctl" "cert" "$$HOME""#);
}
