use std::path::Path;

use super::*;

#[test]
fn the_socket_and_the_log_have_fixed_places() {
    assert_eq!(socket_in(Path::new("/home/a")), Path::new("/home/a/.ssh/azlin-agent/agent.sock"));
    assert_eq!(log_in(Path::new("/data/ws")), Path::new("/data/ws/ssh-signatures.jsonl"));
}

#[test]
fn the_login_item_runs_the_agent_and_escapes_the_path() {
    let (file, text) = login_item(Path::new("/Users/a"), Path::new("/Applications/A & B <x>.app/Contents/MacOS/AzWorkspace"), true);
    assert_eq!(file, Path::new("/Users/a/Library/LaunchAgents/io.azlin.workspace.agent.plist"));
    assert!(text.contains("<string>/Applications/A &amp; B &lt;x&gt;.app/Contents/MacOS/AzWorkspace</string><string>agent</string>"), "{text}");
    assert!(text.contains("<key>RunAtLoad</key><true/>"));

    let (file, text) = login_item(Path::new("/home/a"), Path::new("/opt/a \"q\" $HOME 100%/AzWorkspace"), false);
    assert_eq!(file, Path::new("/home/a/.config/autostart/io.azlin.workspace.agent.desktop"));
    let exec = text.lines().find(|l| l.starts_with("Exec=")).unwrap();
    assert_eq!(exec, r#"Exec="/opt/a \\"q\\" \\$HOME 100%%/AzWorkspace" agent"#);
}

/// An agent that could not start never says `Started`: its one answer was read as a step of an agent that serves, and the window counted
/// a running job for ever.
#[test]
fn an_agent_that_could_not_start_ends_its_job() {
    assert!(!is_progress(&AgentAnswer::Stopped(Err(Words::new("azworkspace-agent-no-keys")))));
    assert!(is_progress(&AgentAnswer::Stopped(Ok(()))), "its start was counted off already");
}
