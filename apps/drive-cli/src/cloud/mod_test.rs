use super::*;

fn argv(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

/// X-DELTA-SYNC7-3: `--dry-run` is a switch of the whole command line and only `gc` reads it. Every
/// other command refuses it with a sentence - before anything is read - instead of doing its work for
/// real: `reencrypt --erase-old-versions --yes --dry-run` erased the old versions. The commands of the
/// usage are sorted below into the ones that change something and the ones that only read; a command
/// the usage gains must be put into one of them, so none is forgotten.
#[test]
fn x_delta_sync7_3_dry_run_is_refused_by_every_command_that_does_not_read_it() {
    let changes = [
        "signup",
        "invite",
        "join",
        "encrypt",
        "unlock",
        "recover",
        "way-back",
        "mail-server",
        "people",
        "new-key",
        "rotate",
        "reencrypt",
        "packs",
        "leaving",
        "up",
        "rm",
        "lockdown",
        "lockdown-cancel",
        "sign-out",
        "restore",
        "refresh",
        "operator",
    ];
    let reads = [
        "config",
        "status",
        "devices",
        "encryption",
        "info",
        "transport",
        "down",
        "ls",
        "restore-status",
        "git-remote",
        "help",
        "sync",
        "share",
    ];
    // The commands of the usage: the first word of each line of its list of commands.
    let list = USAGE
        .split("commands:\n")
        .nth(1)
        .and_then(|rest| rest.split("\nflags ").next())
        .expect("the usage lists the commands");
    let mut in_usage: Vec<&str> = list
        .lines()
        .filter(|line| line.starts_with("  ") && !line.starts_with("   "))
        .filter_map(|line| line.split_whitespace().next())
        .map(|word| word.trim_end_matches(','))
        .filter(|word| word.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
        .collect();
    in_usage.push("share");
    for command in &in_usage {
        assert!(
            changes.contains(command)
                || reads.contains(command)
                || DRY_RUN_COMMANDS.contains(command),
            "the usage lists \"{command}\": say whether it changes something or only reads"
        );
    }
    for command in changes.iter().chain(&reads) {
        let args = Args::parse(&argv(&format!("{command} --dry-run"))).unwrap();
        let refused = refuse_dry_run_where_it_is_not_read(command, &args)
            .expect_err(command)
            .to_string();
        assert!(
            refused.contains("no --dry-run") && refused.contains("gc"),
            "{refused}"
        );
        let plain = Args::parse(&argv(command)).unwrap();
        assert!(
            refuse_dry_run_where_it_is_not_read(command, &plain).is_ok(),
            "{command}"
        );
    }
    // The one command that reads it takes it.
    let gc = Args::parse(&argv("gc --azlin --dry-run")).unwrap();
    assert!(refuse_dry_run_where_it_is_not_read("gc", &gc).is_ok());
    // The line of the finding, word for word.
    let erase = Args::parse(&argv("reencrypt --erase-old-versions --yes --dry-run")).unwrap();
    assert!(refuse_dry_run_where_it_is_not_read("reencrypt", &erase).is_err());
}

/// X-DELTA-SYNC8-8: `run` is the one place the refusal of `--dry-run` is called, and the test enters `run` - not the helper:
/// the refusal comes before anything is read or written, so a transport that fails every call is never asked. RED when the
/// call in `run` is taken out: the command goes on to the account, and the error is another one.
#[test]
fn x_delta_sync8_8_run_refuses_a_dry_run_the_command_does_not_read_before_it_asks_the_network()
{
    use azul_storage::transport::{HttpCall, HttpReply};

    struct Down;
    impl Transport for Down {
        fn send(&self, _call: &HttpCall) -> std::result::Result<HttpReply, String> {
            Err(String::from("the network must not be asked"))
        }
    }
    let net = Net {
        transports: Arc::new(|| Box::new(Down) as Box<dyn Transport>),
        dialer: None,
        of_operator: Box::new(|_| Arc::new(|| Box::new(Down) as Box<dyn Transport>)),
    };
    let args = Args::parse(&argv("reencrypt --erase-old-versions --yes --dry-run")).unwrap();
    let refused = run_verb(&args, &net).expect_err("refused").to_string();
    assert!(
        refused.contains("has no --dry-run") && refused.contains("nothing was done"),
        "{refused}"
    );
}
