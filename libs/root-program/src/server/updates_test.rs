use super::*;

const ON: &str = "APT::Periodic::Update-Package-Lists \"1\";\nAPT::Periodic::Unattended-Upgrade \"1\";\nUnattended-Upgrade::Allowed-Origins:: \"${distro_id}:${distro_codename}-security\";\n";

#[test]
fn updates_are_on_when_both_steps_run_and_security_is_among_the_sources() {
    assert_eq!(settings_say(ON), Updates::On);
    for off in [
        ON.replace("Lists \"1\"", "Lists \"0\""),
        ON.replace("Upgrade \"1\"", "Upgrade \"0\""),
        ON.replace("-security", "-updates"),
        format!("APT::Periodic::Enable \"0\";\n{ON}"),
        // the last value counts
        format!("{ON}APT::Periodic::Unattended-Upgrade \"0\";\n"),
        String::new(),
    ] {
        assert_eq!(settings_say(&off), Updates::Off, "{off}");
    }
}
