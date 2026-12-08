use super::super::{server_page, SiteMap, SERVER_PRODUCT};
use super::*;

fn manifest_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The smallest content file that is valid. The tests below break one thing of it.
const MIN: &str = r#"
[hero]
text = "One sentence. Two sentences."
picture = "p"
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
    let content = Content::parse(CONTENT).unwrap();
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
    let content = Content::parse(CONTENT).unwrap();
    assert!(content.showcase.blocks.len() >= 5, "a showcase, not one picture");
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
fn a_picture_beside_the_text_that_is_not_listed_is_refused() {
    let text = MIN.replace("picture = \"p\"\ndocs_label", "picture = \"z\"\ndocs_label");
    assert!(refused(&text).contains("no picture `z`"));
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
fn the_showcase_blocks_are_features_with_a_picture_and_commands() {
    let content = Content::parse(CONTENT).unwrap();
    let features = content.showcase_features(&|commands| commands.join("|"));
    assert_eq!(features.len(), content.showcase.blocks.len());
    for (f, b) in features.iter().zip(&content.showcase.blocks) {
        assert_eq!(f.name, b.name);
        assert_eq!(f.code.as_deref(), Some(b.commands.join("|").as_str()));
        let image = f.image.as_ref().unwrap();
        assert!(image.src.starts_with("/storage-pages/img/") && image.src.ends_with(".webp"));
        assert!(image.width > 0 && image.height > 0 && !image.alt.is_empty());
        assert!(f.status.is_none() && f.flag.is_none() && f.items.is_empty(), "no label, no chip, no list");
    }
}

#[test]
fn the_page_is_short_and_says_the_status_only_in_the_beta_bar() {
    let html = real_page();
    assert!(html.len() < 60_000, "the page is {} bytes: the long material is on the docs page", html.len());
    assert!(!html.contains("Status:"), "no label");
    assert!(!html.contains("pf-status") && !html.contains("pf-flag"), "no chip");
    assert!(html.contains("Product still in Beta"), "the beta bar is the status of the product");
    for gone in ["What you can do today", "Who it is for", "Compared with S3", "How long a rebuild takes"] {
        assert!(!html.contains(gone), "`{gone}` is on the docs page now");
    }
}

const KNOWN_COMMANDS: [&str; 15] = [
    "status", "check", "disks", "capacity", "connections", "selftest", "locate", "map", "server", "repair",
    "rollout", "image", "prices", "alerts", "dev",
];

#[test]
fn the_commands_of_the_page_are_subcommands_of_azctl_without_cli() {
    // AzCtl is one program, the window and the command line. A command is `azctl <command>`, and the first word is a
    // command of the command reference of azctl (iso/docs/COMMANDS.md of the private repository).
    let content = Content::parse(CONTENT).unwrap();
    for b in &content.showcase.blocks {
        for c in &b.commands {
            assert!(c.starts_with("azctl ") && !c.contains("--cli"), "`{c}` is written as a subcommand");
            let word = c["azctl ".len()..].split_whitespace().next().unwrap();
            assert!(KNOWN_COMMANDS.contains(&word), "`{c}`: `{word}` is not a command of azctl that the page knows");
        }
    }
}

#[test]
fn the_page_is_a_hero_and_one_section_for_each_block_with_no_heading_above_them() {
    let content = Content::parse(CONTENT).unwrap();
    let html = real_page();
    assert!(html.contains("<h1 id=\"hero-heading\">Storage Server</h1>"));
    assert!(html.contains(&format!("<p class=\"hero-subtitle\">{}</p>", content.hero.text)));
    let hero = content.picture(&content.hero.picture).unwrap();
    assert!(html.contains(&format!(
        "<img class=\"hero-image\" src=\"/storage-pages/img/{}\" alt=\"{}\" width=\"{}\" height=\"{}\">",
        hero.file, hero.alt, hero.width, hero.height
    )));
    assert!(!html.contains("sp-showcase-head") && !html.contains("showcase-heading") && !html.contains("Inside AzCtl"));
    let n = content.showcase.blocks.len();
    assert_eq!(html.matches("<section class=\"feature-section\"").count(), n);
    assert_eq!(html.matches("class=\"code-panel\"").count(), n, "commands to the right of every block");
    assert_eq!(html.matches("class=\"copy-btn\"").count(), content.showcase.blocks.iter().map(|b| b.commands.len()).sum::<usize>());
    assert!(html.contains("data-copy=\"azctl check\"") && !html.contains("--cli"));
    assert!(html.contains("ui-landing.css"), "the two-column section needs the stylesheet of /ui");
}

#[test]
fn the_first_block_has_a_sample_output_under_its_command_and_says_what_azctl_is() {
    let content = Content::parse(CONTENT).unwrap();
    let first = &content.showcase.blocks[0];
    assert_eq!(first.commands, ["azctl disks"]);
    assert!(first.output.lines().count() >= 4, "a header and two or three rows");
    assert!(first.text.contains("desktop app and a command-line tool in one program"));
    let html = real_page();
    assert_eq!(html.matches("<pre class=\"command-output\">").count(), 1, "one sample, under the main example");
    let at = html.find("<pre class=\"command-output\">").unwrap();
    assert!(html[at..].starts_with("<pre class=\"command-output\">3 disks, worst first\nNODE  DISK"), "{}", &html[at..at + 120]);
    assert!(html.find("data-copy=\"azctl disks\"").unwrap() < at, "the output stands under the command");
}

#[test]
fn a_sample_output_is_a_few_short_ascii_lines() {
    let nine = format!("{MIN}\noutput = \"{}\"\n", "line\\n".repeat(9));
    assert!(refused(&nine).contains("sample output"));
    let wide = format!("{MIN}\noutput = \"{}\"\n", "x".repeat(81));
    assert!(refused(&wide).contains("sample output"));
    let ok = format!("{MIN}\noutput = \"a\\nb\"\n");
    assert_eq!(Content::parse(&ok).unwrap().showcase.blocks[0].output, "a\nb");
}
