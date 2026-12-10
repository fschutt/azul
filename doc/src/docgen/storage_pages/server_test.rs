use super::super::{server_page, SiteMap, SERVER_PRODUCT};
use super::*;

fn manifest_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The smallest content file that is valid. The tests below break one thing of it.
const MIN: &str = r#"
[hero]
text = "One sentence. Two sentences."
docs_label = "Documentation"

[[picture]]
id = "p"
file = "p.webp"
width = 10
height = 10
alt = "A picture."

[[picture]]
id = "q"
file = "q.webp"
width = 10
height = 10
alt = "Another picture."

[showcase]
name = "Inside"
text = "One sentence."

[[showcase.block]]
name = "A"
text = "One."
picture = "p"
commands = ["AzCtl --cli status"]
"#;

fn refused(text: &str) -> String {
    Content::parse(text).unwrap_err()
}

fn real_page() -> String {
    let text = content_text();
    let content = Content::parse(&text).unwrap();
    let map = SiteMap::embedded();
    server_page(map.product(SERVER_PRODUCT).unwrap(), &content, "/storage/docs")
}

#[test]
fn the_smallest_content_file_is_valid() {
    let content = Content::parse(MIN).unwrap();
    assert_eq!(content.showcase.blocks.len(), 1);
    assert!(content.picture("q").is_some() && content.picture("z").is_none());
}

#[test]
fn the_real_content_file_is_valid_and_its_texts_are_plain_ascii() {
    let text = content_text();
    assert_eq!(&*text, CONTENT);
    let content = Content::parse(&text).unwrap();
    assert!(content.problems().is_empty());
    assert!(content.showcase.blocks.len() >= 9, "a rich showcase of user-perspective blocks");
    assert!(content.pictures.len() >= 10);
    assert!(content.hero.text.is_ascii());
}

#[test]
fn the_text_under_the_title_is_a_few_plain_sentences() {
    let too_many = MIN.replace("One sentence. Two sentences.", "A one. B two. C three. D four.");
    assert!(refused(&too_many).contains("at most 3 sentences"));
    let too_long = MIN.replace("One sentence. Two sentences.", &vec!["word"; 61].join(" "));
    assert!(refused(&too_long).contains("60 words"));
    let content = Content::parse(CONTENT).unwrap();
    assert!(sentences(&content.hero.text) <= 3 && words(&content.hero.text) <= 60);
}

#[test]
fn the_hero_has_no_picture_of_its_own_because_the_picture_of_the_screenshot_job_stands_there() {
    let text = MIN.replace("docs_label", "picture = \"p\"\ndocs_label");
    assert!(refused(&text).contains("unknown field `picture`"), "{}", refused(&text));
}

#[test]
fn a_block_names_a_picture_that_exists_and_no_other_block_uses() {
    let unknown = MIN.replace("name = \"A\"\ntext = \"One.\"\npicture = \"p\"", "name = \"A\"\ntext = \"One.\"\npicture = \"z\"");
    assert!(refused(&unknown).contains("there is no picture `z`"));
    let twice = format!(
        "{MIN}\n[[showcase.block]]\nname = \"B\"\ntext = \"Two.\"\npicture = \"p\"\ncommands = [\"AzCtl --cli check\"]\n"
    );
    assert!(refused(&twice).contains("stands in another block"));
}

#[test]
fn a_block_has_two_sentences_at_most_and_a_name_of_its_own() {
    let three = MIN.replace("text = \"One.\"", "text = \"One. Two. Three.\"");
    assert!(refused(&three).contains("at most 2 sentences"));
    let long = MIN.replace("text = \"One.\"", &format!("text = \"{}\"", vec!["word"; 41].join(" ")));
    assert!(refused(&long).contains("40 words"));
    let twice = format!(
        "{MIN}\n[[showcase.block]]\nname = \"A\"\ntext = \"Two.\"\npicture = \"q\"\ncommands = [\"AzCtl --cli check\"]\n"
    );
    assert!(refused(&twice).contains("listed twice"));
}

#[test]
fn the_commands_of_a_block_are_one_to_three_lines_of_azctl() {
    let none = MIN.replace("commands = [\"AzCtl --cli status\"]", "commands = []");
    assert!(refused(&none).contains("one to 3 commands"));
    let four = MIN.replace(
        "commands = [\"AzCtl --cli status\"]",
        "commands = [\"AzCtl --cli a\", \"AzCtl --cli b\", \"AzCtl --cli c\", \"AzCtl --cli d\"]",
    );
    assert!(refused(&four).contains("one to 3 commands"));
    let other = MIN.replace("AzCtl --cli status", "rm -rf /");
    assert!(refused(&other).contains("starts with `AzCtl --cli `"));
    let long = MIN.replace("AzCtl --cli status", &format!("AzCtl --cli {}", "x".repeat(80)));
    assert!(refused(&long).contains("at most 80 characters"));
}

#[test]
fn a_showcase_without_a_block_and_a_duplicate_picture_are_refused() {
    let cut = MIN.split("[[showcase.block]]").next().unwrap();
    assert!(refused(cut).contains("no block"));
    let dup = format!("{MIN}\n[[picture]]\nid = \"p\"\nfile = \"x.webp\"\nwidth = 1\nheight = 1\nalt = \"x\"\n");
    assert!(refused(&dup).contains("listed twice"));
    let no_alt = MIN.replace("alt = \"A picture.\"", "alt = \"\"");
    assert!(refused(&no_alt).contains("alt text"));
    let id = MIN.replace("id = \"q\"", "id = \"Q_1\"");
    assert!(refused(&id).contains("lower-case"));
}

#[test]
fn the_blocks_without_a_picture_have_lines_that_fit_the_code_column() {
    let content = Content::parse(CONTENT).unwrap();
    let words_only: Vec<_> = content.showcase.blocks.iter().filter(|b| b.picture.is_empty()).collect();
    assert!(words_only.len() >= 4, "logs, network, backups and certificates have no picture");
    for b in words_only {
        assert!(!b.terminal.is_empty(), "{}: a block without a picture has a printed session", b.name);
        for line in &b.terminal {
            // A command has the Copy button beside it, so it holds a little less.
            let (len, max) = match line.strip_prefix("$ ") {
                Some(command) => (command.chars().count(), 58),
                None => (line.chars().count(), 64),
            };
            assert!(len <= max, "{}: `{line}` is {len} characters, the column holds {max}", b.name);
        }
    }
}

#[test]
fn every_line_of_every_block_fits_the_code_column_so_that_nothing_scrolls_sideways() {
    // The code column shows 66 characters at the widest layout. A command has the Copy button beside it,
    // so it holds a little less. Both limits leave a margin.
    let content = Content::parse(CONTENT).unwrap();
    assert!(content.showcase.blocks.len() >= 14, "every block of the page is checked");
    for b in &content.showcase.blocks {
        let output_lines = b.output.lines().map(str::to_string);
        let commands = b.commands.iter().map(|c| format!("$ {c}"));
        for line in b.terminal.iter().cloned().chain(output_lines).chain(commands) {
            let (len, max) = match line.strip_prefix("$ ") {
                Some(command) => (command.chars().count(), 58),
                None => (line.chars().count(), 64),
            };
            assert!(len <= max, "{}: `{line}` is {len} characters, the column holds {max}", b.name);
        }
    }
}

#[test]
fn the_pictures_exist_and_stay_small() {
    let content = Content::parse(CONTENT).unwrap();
    let dir = manifest_dir().join("storage_pages").join("img");
    let mut total = 0;
    for p in &content.pictures {
        let bytes = std::fs::read(dir.join(&p.file)).unwrap_or_else(|e| panic!("picture {}: {e}", p.file));
        assert!(bytes.len() <= 120_000, "{} is {} bytes", p.file, bytes.len());
        total += bytes.len();
    }
    assert!(total <= 600_000, "the pictures are {total} bytes together");
}

#[test]
fn the_page_is_short_and_says_the_status_only_in_the_beta_bar() {
    let html = real_page();
    // Every command of a printed session has a panel of its own, so the page carries about 270 bytes of
    // markup for each of its commands more than it did with one panel for a whole session.
    assert!(html.len() < 64_000, "the page is {} bytes: the long material is on the docs page", html.len());
    assert!(!html.contains("Status:"), "no label");
    assert!(!html.contains("pf-status") && !html.contains("pf-flag"), "no chip");
    assert!(html.contains("Product still in Beta"), "the beta bar is the status of the product");
    for gone in ["What you can do today", "Who it is for", "Compared with S3", "How long a rebuild takes"] {
        assert!(!html.contains(gone), "`{gone}` is on the docs page now");
    }
}

#[test]
fn the_page_is_a_hero_and_one_section_for_each_block_with_no_heading_above_them() {
    let content = Content::parse(&content_text()).unwrap();
    let html = real_page();
    assert!(html.contains("<h1 id=\"hero-heading\">Run your own datacenter. Or rent ours.</h1>"));
    assert!(html.contains("<title>Storage Server - Azlin</title>"), "the page title keeps the name of the product");
    assert!(html.contains(&format!("<p class=\"hero-subtitle\">{}</p>", content.hero.text)));
    // the hero picture is the one of the screenshot job: the top band has its marker, and no picture of its own
    let band = &html[html.find("<section class=\"hero\"").unwrap()..html.find("</section>").unwrap()];
    assert!(band.contains("<!-- HERO_PICTURE storage -->"), "{band}");
    assert!(!band.contains("<img"), "{band}");
    assert!(!html.contains("sp-showcase-head") && !html.contains("showcase-heading") && !html.contains("Inside AzCtl"));
    let n = content.showcase.blocks.len();
    assert_eq!(html.matches("<section class=\"feature-section\"").count(), n);
    assert_eq!(html.matches("<div class=\"feature-code\">").count(), n, "commands to the right of every block");
    // One panel for each command of a printed session; a block of the other kind has one panel.
    let panels: usize = content
        .showcase
        .blocks
        .iter()
        .map(|b| if b.terminal.is_empty() { 1 } else { b.terminal.iter().filter(|l| l.starts_with("$ ")).count() })
        .sum();
    assert_eq!(html.matches("class=\"code-panel\"").count(), panels, "one panel for each command");
    let expected_copy_btns: usize = content
        .showcase
        .blocks
        .iter()
        .map(|b| b.commands.len() + b.terminal.iter().filter(|l| l.starts_with("$ ")).count())
        .sum();
    assert_eq!(html.matches("class=\"copy-btn\"").count(), expected_copy_btns);
    assert!(html.matches("<pre class=\"out\">").count() >= n, "every block renders terminal output");
    assert!(html.contains("data-copy=\"azctl check\"") && !html.contains("--cli"));
    assert!(html.contains("ui-landing.css"), "the two-column section needs the stylesheet of /ui");
}

#[test]
fn the_first_block_has_a_sample_output_under_its_command_and_every_section_has_a_command_with_its_output() {
    let content = Content::parse(&content_text()).unwrap();
    let first = &content.showcase.blocks[0];
    assert_eq!(first.terminal.first().map(String::as_str), Some("$ azctl disks"));
    assert_eq!(first.name, "Spot failing disks early");
    assert!(first.terminal.iter().filter(|l| l.starts_with("$ ")).count() >= 2 && first.terminal.len() >= 8, "two commands with a table of output each");
    assert!(first.text.contains("from AzCtl's app or CLI") && first.text.contains("Sample data shown"), "{}", first.text);
    let html = real_page();
    let cmd_at = html.find("data-copy=\"azctl disks\"").unwrap();
    let out_at = html.find("<pre class=\"out\">NODE  DC    DISK  STATE").unwrap();
    assert!(cmd_at < out_at, "the sample output stands under its command");

    // Every single showcase section renders non-empty command + output HTML.
    for section in html.split("<section class=\"feature-section\"").skip(1) {
        let end = section.find("</section>").unwrap();
        let body = &section[..end];
        let copy_pos = body
            .find("data-copy=\"azctl ")
            .or_else(|| body.find("data-copy=\"azdrive "))
            .expect("command copy button in section");
        let pre_pos = body.find("<pre class=\"out\">").expect("terminal output in section");
        assert!(copy_pos < pre_pos, "command precedes output in section");
        let after_pre = &body[pre_pos + "<pre class=\"out\">".len()..];
        let out_text = &after_pre[..after_pre.find("</pre>").unwrap()];
        assert!(!out_text.trim().is_empty(), "non-empty terminal output in section");
    }
}

#[test]
fn a_sample_output_is_a_few_short_ascii_lines() {
    let too_many = format!("{MIN}\noutput = \"{}\"\n", "line\\n".repeat(OUTPUT_LINES_MAX + 1));
    assert!(refused(&too_many).contains("sample output"));
    let wide = format!("{MIN}\noutput = \"{}\"\n", "x".repeat(OUTPUT_CHARS_MAX + 1));
    assert!(refused(&wide).contains("sample output"));
    let ok = format!("{MIN}\noutput = \"a\\nb\"\n");
    assert_eq!(Content::parse(&ok).unwrap().showcase.blocks[0].output, "a\nb");
}

#[test]
fn a_terminal_session_starts_with_azctl_and_every_command_has_output() {
    let with_terminal = |lines: &str| {
        MIN.replace("commands = [\"AzCtl --cli status\"]", &format!("terminal = [{lines}]"))
    };
    let both = format!("{MIN}\nterminal = [\"$ azctl status\", \"ok\"]\n");
    assert!(refused(&both).contains("either `terminal` or `commands`"));

    let no_prompt = with_terminal("\"azctl status\", \"ok\"");
    assert!(refused(&no_prompt).contains("starts with `$ azctl `"));

    let bad_second = with_terminal("\"$ azctl status\", \"ok\", \"$ rm -rf /\", \"no\"");
    assert!(refused(&bad_second).contains("must start with `$ azctl `"));

    let missing_first_out = with_terminal("\"$ azctl status\", \"$ azctl check\", \"ok\"");
    assert!(refused(&missing_first_out).contains("needs at least one output line"));

    let missing_last_out = with_terminal("\"$ azctl status\"");
    assert!(refused(&missing_last_out).contains("needs at least one output line"));

    let too_wide = with_terminal(&format!("\"$ azctl status\", \"{}\"", "x".repeat(TERMINAL_CHARS_MAX + 1)));
    assert!(refused(&too_wide).contains("ASCII characters"));

    let too_many_lines: String = std::iter::once("\"$ azctl status\"".to_string())
        .chain((0..TERMINAL_LINES_MAX).map(|i| format!("\"row {i}\"")))
        .collect::<Vec<_>>()
        .join(", ");
    assert!(refused(&with_terminal(&too_many_lines)).contains("24 lines"));

    let valid = with_terminal("\"$ azctl status\", \"b1  ok\", \"$ azctl check\", \"verdict: OK\"");
    let parsed = Content::parse(&valid).unwrap();
    assert_eq!(parsed.showcase.blocks[0].terminal.len(), 4);
}

// ---- blocks with and without a picture, and the commands of azctl ----------------------------------

#[test]
fn the_showcase_blocks_are_features_with_commands_and_a_picture_where_the_block_has_one() {
    let min = Content::parse(MIN).unwrap();
    let min_features = min.showcase_features(&|commands| commands.join("|"));
    assert_eq!(min_features[0].code.as_deref(), Some("AzCtl --cli status"));

    let content = Content::parse(&content_text()).unwrap();
    let features = content.showcase_features(&|commands| commands.join("|"));
    assert_eq!(features.len(), content.showcase.blocks.len());
    let mut with_picture = 0;
    for (f, b) in features.iter().zip(&content.showcase.blocks) {
        assert_eq!(f.name, b.name);
        assert!(!b.terminal.is_empty(), "block `{}` uses a rich terminal session", b.name);
        let expected = crate::docgen::example_block::terminal_column_html(&b.terminal);
        assert_eq!(f.code.as_deref(), Some(expected.as_str()));
        if b.picture.is_empty() {
            assert!(f.image.is_none(), "`{}` has no picture", b.name);
        } else {
            let image = f.image.as_ref().unwrap();
            assert!(image.src.starts_with("/storage-pages/img/") && image.src.ends_with(".webp"));
            assert!(image.width > 0 && image.height > 0 && !image.alt.is_empty());
            with_picture += 1;
        }
        assert!(f.flag.is_none() && f.items.is_empty(), "no chip, no list");
    }
    assert!(with_picture >= 10 && with_picture < features.len(), "the pictures of AzCtl stay, and some blocks are commands only");
}

#[test]
fn a_block_may_have_no_picture_but_a_picture_it_names_must_exist_and_stand_once() {
    let none = MIN.replace("picture = \"p\"\ncommands = [\"AzCtl --cli status\"]", "commands = [\"AzCtl --cli status\"]");
    assert_ne!(none, MIN);
    let content = Content::parse(&none).unwrap();
    assert!(content.showcase.blocks[0].picture.is_empty());
    let features = content.showcase_features(&|commands| commands.join("|"));
    assert!(features[0].image.is_none());
    // two blocks without a picture do not count as one picture used twice
    let two = format!("{none}\n[[showcase.block]]\nname = \"B\"\ntext = \"Two.\"\ncommands = [\"AzCtl --cli check\"]\n");
    assert!(Content::parse(&two).is_ok());
    // a name that is no picture is still refused
    let unknown = none.replace("commands = [\"AzCtl --cli status\"]", "picture = \"z\"\ncommands = [\"AzCtl --cli status\"]");
    assert!(refused(&unknown).contains("there is no picture `z`"));
}

/// The commands of the command reference of azctl (`iso/docs/COMMANDS.md` of the private
/// repository): the words that can follow `azctl`.
static AZCTL_COMMANDS: &[&str] = &[
    "init", "config", "schema", "db", "block", "node", "bucket", "key", "creds", "dev", "test", "build", "revoke",
    "node-config", "status", "logs", "report", "disks", "site", "disk", "map", "server", "profile", "repair", "check",
    "scrub", "capacity", "connections", "net", "speed", "selftest", "reports", "payments", "prices", "drives", "archive",
    "finance", "authority", "audit", "trace", "locate", "watch", "alerts", "secrets", "providers", "lb", "dns", "vswitch",
    "firewall", "cert", "release", "image", "pair", "approvers", "rollout", "rollback", "incident", "link", "overflow",
    "canary", "offsite", "backup", "verify", "trial", "voucher", "jwt",
];

/// The subcommands of `azdrive` that exist in `examples/azdrive-cli` (its `help` lists them).
static AZDRIVE_COMMANDS: &[&str] = &[
    "put", "get", "ls", "rm", "backup", "restore", "hook", "login", "logout", "whoami", "keygen", "completions", "man", "help",
];

#[test]
fn the_commands_of_the_page_are_subcommands_of_azctl_or_azdrive_that_exist_and_are_written_without_cli() {
    // AzCtl is one program, the window and the command line. A command is `azctl <command>`, and the
    // first word is a command of the command reference of azctl. A block of the drive command line
    // shows `azdrive <command>`, and the first word is a subcommand of that program.
    let content = Content::parse(&content_text()).unwrap();
    let mut seen: Vec<&str> = Vec::new();
    for b in &content.showcase.blocks {
        let cmds: Vec<&str> = b
            .commands
            .iter()
            .map(String::as_str)
            .chain(b.terminal.iter().filter_map(|l| l.strip_prefix("$ ")))
            .collect();
        assert!(!cmds.is_empty(), "block `{}` has at least one command", b.name);
        for c in cmds {
            assert!(!c.contains("--cli"), "`{c}` is written as a subcommand");
            if let Some(rest) = c.strip_prefix("azdrive ") {
                let word = rest.split_whitespace().next().unwrap();
                assert!(AZDRIVE_COMMANDS.contains(&word), "`{c}`: `{word}` is not a command of azdrive");
            } else {
                assert!(c.starts_with("azctl "), "`{c}` is a command of azctl or azdrive");
                let word = c["azctl ".len()..].split_whitespace().next().unwrap();
                assert!(AZCTL_COMMANDS.contains(&word), "`{c}`: `{word}` is not a command of azctl");
                seen.push(word);
            }
        }
    }
    // what a user can do: look, read, back up, keep certificates, grow, update, sell, try
    for word in [
        "status", "check", "disks", "capacity", "connections", "selftest", "locate", "map", "server", "repair", "rollout",
        "image", "prices", "alerts", "dev", "node", "trace", "net", "speed", "backup", "offsite", "cert", "dns",
    ] {
        assert!(seen.contains(&word), "the page shows `azctl {word}`");
    }
}

#[test]
fn the_azdrive_block_says_who_can_read_a_backup_and_shows_only_what_exists_today() {
    let content = Content::parse(&content_text()).unwrap();
    let b = content
        .showcase
        .blocks
        .iter()
        .find(|b| b.name == "Backups from the command line")
        .expect("the block of the drive command line");
    assert!(b.picture.is_empty(), "a session, no picture");
    assert!(b.text.contains("holds only a public key") && b.text.contains("cannot read one"), "the rule: {}", b.text);
    let commands: Vec<&str> = b.terminal.iter().filter_map(|l| l.strip_prefix("$ azdrive ")).collect();
    let words: Vec<String> = commands.iter().map(|c| c.split_whitespace().take(2).collect::<Vec<_>>().join(" ")).collect();
    assert_eq!(words, ["keygen bk", "backup db", "backup verify", "backup prune"], "{commands:?}");
    assert!(commands.iter().any(|c| c.starts_with("backup verify") && c.contains("--secret-file")), "verify needs the secret key");
    assert!(commands.iter().any(|c| c.starts_with("backup prune") && c.contains("--dry-run")), "prune is shown as a dry run");
    // what is not there yet is not shown, and no number of speed is claimed
    let all = format!("{}\n{}", b.text, b.terminal.join("\n"));
    for not_yet in ["--restore-test", "--pairing", "--device-code", "backup dir", "restore dir", "binlog", "Windows"] {
        assert!(!all.contains(not_yet), "`{not_yet}` does not exist yet");
    }
    for speed in ["MB/s", "MiB/s", "GiB/s", "faster", "fastest"] {
        assert!(!all.contains(speed), "no speed is claimed: `{speed}`");
    }
    // the paths of the CI runner are not in the sample
    assert!(!all.contains("/tmp/") && !all.contains("/home/runner"), "{all}");
}

#[test]
fn the_new_blocks_show_backups_certificates_logs_and_the_network_with_sample_output() {
    let content = Content::parse(&content_text()).unwrap();
    let html = real_page();
    for (name, commands) in [
        ("Back up and test control data", &["azctl backup schedule", "azctl backup export --offsite", "azctl backup drill --from", "azctl offsite status --node n1"][..]),
        ("Keep certificates and DNS in order", &["azctl cert status", "azctl cert renew --dry-run", "azctl dns stale"][..]),
        ("Read server logs without logging in", &["azctl node logs n2 --since 30m --level warn", "azctl node logs n2 --boot", "azctl trace n2-"][..]),
        ("Check network health and speed", &["azctl net", "azctl speed"][..]),
    ] {
        let b = content.showcase.blocks.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("{name}"));
        assert!(b.picture.is_empty(), "{name}: AzCtl has no picture for it");
        assert!(b.terminal.len() >= 8, "{name}: commands with output under each");
        for c in commands {
            assert!(b.terminal.iter().any(|l| l.starts_with(&format!("$ {c}"))), "{name}: `{c}`");
        }
        assert!(html.contains(&format!("<h2 class=\"feature-title\">{name}</h2>")), "{name}");
    }
}

#[test]
fn the_capacity_and_the_prices_of_the_samples_are_those_of_azctl() {
    let content = Content::parse(&content_text()).unwrap();
    let text = |name: &str| {
        let b = content.showcase.blocks.iter().find(|b| b.name.starts_with(name)).unwrap_or_else(|| panic!("{name}"));
        format!("{}\n{}", b.text, b.terminal.join("\n"))
    };
    // fill against the thresholds 40, 50 and 85 percent
    let capacity = text("Plan disk growth");
    assert!(capacity.contains("thresholds: warn 40%  order 50%  stop placing 85%"), "{capacity}");
    assert!(!capacity.contains("70%"), "{capacity}");
    // the ladder of the storage server, the same sizes and prices as the Sync SDK page shows
    let prices = text("Set prices capped");
    for row in [
        "100GB   100 GB    1.49 EUR    14.99 EUR",
        "200GB   200 GB    2.49 EUR    24.99 EUR",
        "500GB   500 GB    5.49 EUR    59.99 EUR",
        "1TB       1 TB    5.99 EUR    59.99 EUR",
        "2TB       2 TB   11.99 EUR   119.99 EUR",
    ] {
        assert!(prices.contains(row), "{row}: {prices}");
    }
}
