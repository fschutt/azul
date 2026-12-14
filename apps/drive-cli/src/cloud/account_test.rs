use super::{super::usage::USAGE, *};

fn argv(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

/// X-AR5b-1: `sync` and `share` of the command line store nothing in the clear any more: they
/// are refused whatever the drive is, and the flags only they took are gone.
#[test]
fn x_ar5b_1_sync_and_share_are_refused_and_their_flags_are_gone() {
    for command in ["sync", "share"] {
        let refused = cmd_not_through_the_encryption(command)
            .unwrap_err()
            .to_string();
        assert!(refused.starts_with(command), "{refused}");
        assert!(
            refused.contains("does not go through the encryption"),
            "{refused}"
        );
    }
    for flag in [
        "--exclude",
        "--allow-mass-delete",
        "--allow-burst",
        "--prefix",
        "--expires",
    ] {
        assert!(
            Args::parse(&argv(&format!("sync ./notes {flag}"))).is_err(),
            "{flag}"
        );
    }
    assert!(
        !USAGE.contains("--allow-mass-delete"),
        "the usage still offers a plaintext sync"
    );
}

/// AZ-K16: a join or recovery code in the arguments shows in ps and in the shell's history, so
/// it is refused (and not quoted back); a file or stdin is read.
#[test]
fn az_k16_a_code_in_the_arguments_is_refused_and_a_file_is_read() {
    let on_argv = Args::parse(&argv("join dt_f.0.the-secret")).unwrap();
    let refused = code_argument(&on_argv, "join", "join")
        .unwrap_err()
        .to_string();
    assert!(refused.contains("--code-file"), "{refused}");
    assert!(
        !refused.contains("the-secret"),
        "the code is not said back: {refused}"
    );
    let none = Args::parse(&argv("recover")).unwrap();
    assert!(code_argument(&none, "recovery", "recover").is_err());

    let dir = std::env::temp_dir().join(format!("azcloud-code-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("code.txt");
    std::fs::write(&file, "the code\n").unwrap();
    let from_file = Args::parse(&[
        String::from("join"),
        String::from("--code-file"),
        file.display().to_string(),
    ])
    .unwrap();
    assert_eq!(
        code_argument(&from_file, "join", "join").unwrap().trim(),
        "the code"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
