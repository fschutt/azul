//! How a text for a shell looks, and which part of it is a value.
//!
//! The marks are signs that prose does not have: `$(`, `2>/dev/null`, a line that begins with `chmod `. PowerShell, AppleScript, VBScript and the
//! `if ...; then` of a script are known by their own words.

/// Found anywhere in a text.
static ANYWHERE: &[&str] = &[
    "$(", ">/dev/null", "> /dev/null", "2>&1", "2>/dev/null", "|| exit", "|| true", "<<'", "set -e", "set -u", "| sudo ", "| grep ", "| awk ", "| tail ",
    "| head ", "| base64", "$env:", "-ErrorAction", "New-Object ", "Start-Process", "tell application", "display notification", "do shell script",
    "choose folder", "CreateObject(", "/bin/sh -c", "<string>-c</string>",
];

/// Found at the beginning of a line.
static LINE_STARTS: &[&str] = &[
    "#!/", "if [ ", "if ! ", "trap '", "umask ", "rm -", "mv -", "cp -", "mkdir -", "chmod ", "chown ", "cat > ", "cat <<", "printf '", "echo '", "echo \"",
    "apt-get ", "curl -", "install -d", "install -m", "sh -c", "bash -c", "runuser ", "ulimit ", "setx ", "cmd /c ",
];

/// Stands for a value in a text that `format!` fills in.
const VALUE: char = '\u{1}';

/// Whether a shell, PowerShell or AppleScript is meant to run this text.
pub fn is_for_a_shell(text: &str) -> bool {
    ANYWHERE.iter().any(|mark| text.contains(mark)) || quotes_a_variable(text) || cuts_a_variable(text) || text.lines().any(line_is_for_a_shell)
}

fn line_is_for_a_shell(line: &str) -> bool {
    let line = line.trim_start();
    let comes_later = |first: &str, then: &str| line.find(first).is_some_and(|at| line[at..].contains(then));
    let sets_a_variable = line.strip_prefix("export ").is_some_and(|rest| {
        let name = rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == VALUE);
        name.len() < rest.len() && name.starts_with('=')
    });
    let as_root = line.strip_prefix("sudo ").and_then(|rest| rest.split_once(' ')).is_some_and(|(program, _)| {
        !program.is_empty() && program.chars().all(|c| c.is_ascii_alphanumeric() || "./_-".contains(c))
    });
    let joined = line.split(" && ").collect::<Vec<_>>().windows(2).any(|two| !two[0].is_empty() && !two[1].is_empty());
    LINE_STARTS.iter().any(|mark| line.starts_with(mark))
        || sets_a_variable
        || as_root
        || joined
        || comes_later("if ", "; then")
        || comes_later("while ", "; do")
        || comes_later("until ", "; do")
        || (comes_later("for ", " in ") && comes_later(" in ", "; do"))
}

/// `"$HOME`, at the beginning of a word.
fn quotes_a_variable(text: &str) -> bool {
    text.match_indices("\"$").any(|(at, mark)| {
        let begins = text[..at].chars().next_back().is_none_or(|c| c.is_whitespace() || c == '=' || c == '(');
        begins && text[at + mark.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || "@*#?".contains(c))
    })
}

/// `${NAME:-other}`, `${NAME//a/b}`, `${NAME%.txt}`: a message to a person has only `${NAME}`.
fn cuts_a_variable(text: &str) -> bool {
    text.match_indices("${").any(|(at, mark)| {
        let rest = &text[at + mark.len()..];
        let after = rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
        after.len() < rest.len() && [":-", ":?", ":=", ":+", "//", "%", "#"].iter().any(|cut| after.starts_with(cut))
    })
}

/// The text of a format macro as it comes out, with [`VALUE`] for what is filled in, and whether something other than a constant is filled in.
/// `{LOCK}` is a constant: its text stands in our source.
pub fn filled_in(format: &str) -> (String, bool) {
    let (mut out, mut has_a_value) = (String::new(), false);
    let mut rest = format;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        let (sign, behind) = rest[at..].split_at(1);
        if let Some(more) = behind.strip_prefix(sign) {
            out.push_str(sign);
            rest = more;
        } else if let Some((name, more)) = behind.split_once('}').filter(|_| sign == "{") {
            out.push(VALUE);
            has_a_value |= !is_a_constant(name.split(':').next().unwrap_or(name));
            rest = more;
        } else {
            rest = behind;
        }
    }
    out.push_str(rest);
    (out, has_a_value)
}

/// `LOCK_FILE`: how a constant is written in Rust.
pub fn is_a_constant(name: &str) -> bool {
    name.len() > 1 && name.starts_with(|c: char| c.is_ascii_uppercase()) && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// The programs that run a text.
pub fn is_a_shell(program: &str) -> bool {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    matches!(name.strip_suffix(".exe").unwrap_or(name), "sh" | "bash" | "dash" | "zsh" | "cmd" | "powershell" | "pwsh" | "osascript")
}

/// The word in front of the text that a shell runs: `-c`, `-lc`, `/C`, `-Command`, and `-e` of osascript.
pub fn announces_a_text(word: &str) -> bool {
    matches!(word, "-c" | "-lc" | "-ec" | "-euc" | "-e" | "/C" | "/c" | "-Command" | "-command" | "-EncodedCommand")
}
