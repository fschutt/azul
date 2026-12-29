//! The finders for workflows, Python, shell, JavaScript, PHP and PowerShell. They read line by line.

use crate::marks::{announces_a_text, is_a_shell};

/// A line where text with a value is run, and what it holds.
pub type Line = (usize, String);

/// The finder for a file, by its name and its first line. `None`: a file that nobody runs.
pub fn finder(file: &str, text: &str) -> Option<fn(&str) -> Vec<Line>> {
    let name = file.rsplit('/').next().unwrap_or(file);
    let is_workflow = file.starts_with(".github/") || matches!(name, "action.yml" | "action.yaml");
    match name.rsplit_once('.').map(|(_, end)| end) {
        Some("yml" | "yaml") if is_workflow => Some(workflow),
        Some("py") => Some(python),
        Some("sh" | "bash") => Some(shell),
        Some("js" | "mjs" | "cjs" | "ts") => Some(javascript),
        Some("php") => Some(php),
        Some("ps1") => Some(powershell),
        Some(_) => None,
        None => text.lines().next().filter(|first| first.starts_with("#!") && first.split(['/', ' ']).any(is_a_shell)).map(|_| shell as fn(&str) -> Vec<Line>),
    }
}

/// The lines that are no comment and that `is` accepts.
fn lines(text: &str, comments: &[&str], is: impl Fn(&str) -> bool) -> Vec<Line> {
    let code = text.lines().enumerate().filter(|(_, line)| !comments.iter().any(|sign| line.trim_start().starts_with(sign)));
    code.filter(|(_, line)| is(line)).map(|(at, line)| (at + 1, line.trim().to_string())).collect()
}

fn is_word_sign(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `word` stands in the line and what is directly before it is accepted by `before`.
fn stands(line: &str, word: &str, before: impl Fn(Option<char>) -> bool) -> bool {
    line.match_indices(word).any(|(at, _)| before(line[..at].chars().next_back()))
}

/// `${{ inputs.name }}` in the text of a `run:`. GitHub fills it in before the shell reads the line. A value goes into `env:` and is read as `"$NAME"`.
pub fn workflow(text: &str) -> Vec<Line> {
    let mut found = Vec::new();
    let mut block: Option<usize> = None;
    for (at, line) in text.lines().enumerate() {
        let depth = line.len() - line.trim_start().len();
        if block.is_some_and(|run| !line.trim().is_empty() && depth <= run) {
            block = None;
        }
        let entry = line.trim_start();
        let entry_depth = if entry.starts_with("- ") { depth + 2 } else { depth };
        let body = match entry.strip_prefix("- ").unwrap_or(entry).strip_prefix("run:") {
            // `run:` below `jobs:` can also be the name of a job, and then no text stands behind it
            Some(body) if block.is_none() && (entry_depth > 2 || !body.trim().is_empty()) => {
                block = Some(entry_depth);
                body
            }
            _ if block.is_some() => line,
            _ => continue,
        };
        let filled_in = body.split("${{").skip(1).filter_map(|rest| rest.split_once("}}")).map(|(value, _)| value.trim());
        found.extend(filled_in.filter(|value| !is_our_own_word(value)).map(|value| (at + 1, value.to_string())));
    }
    found
}

/// A number of the run, a commit, a fixed word, or a line of the table `matrix` that stands in the same file.
fn is_our_own_word(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    parts.iter().all(|part| part.chars().all(|c| is_word_sign(c) || c == '-'))
        && matches!(
            parts[..],
            ["matrix" | "strategy", ..]
                | ["runner", "os" | "arch" | "temp"]
                | ["github", "sha" | "run_id" | "run_number" | "run_attempt" | "repository" | "workspace" | "event_name" | "action_path"]
                | ["github", "event", "number"]
                | ["github", "event", "pull_request", "number"]
                | ["job", "status"]
                | ["steps", _, "outcome" | "conclusion"]
                | ["steps", _, "outputs", "cache-hit"]
                | ["needs", _, "result"]
        )
}

/// `shell=True`, `os.system(...)`, and `["bash", "-c", text]` with a text that is put together.
pub fn python(text: &str) -> Vec<Line> {
    lines(text, &["#"], |line| {
        let tight: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        let calls = ["os.system(", "os.popen(", "getoutput("].into_iter().any(|call| stands(&tight, call, |c| !c.is_some_and(is_word_sign)));
        calls || stands(&tight, "shell=True", |c| !c.is_some_and(is_word_sign)) || starts_a_shell(&tight)
    })
}

/// `"bash","-c",` and then something other than a fixed text. The line has no blanks.
fn starts_a_shell(tight: &str) -> bool {
    let mut parts = tight.split([',', '[', '(']);
    let quoted = |part: &str| part.trim_matches(['"', '\'']).to_string();
    let is_quoted = |part: &str| part.starts_with(['"', '\'']);
    let mut shell_seen = false;
    while let Some(part) = parts.next() {
        if is_quoted(part) && is_a_shell(&quoted(part)) {
            shell_seen = true;
        } else if shell_seen && is_quoted(part) && announces_a_text(&quoted(part)) {
            return parts.next().is_some_and(|text| !text.is_empty() && !is_quoted(text));
        } else if !(is_quoted(part) && part.contains('-')) {
            shell_seen = false;
        }
    }
    false
}

/// `eval`, `bash -c "... $NAME"`, `ssh host "... $NAME ..."`, and a here-document with values that goes into a shell or a script.
pub fn shell(text: &str) -> Vec<Line> {
    lines(text, &["#"], |line| {
        let begins = |c: Option<char>| c.is_none_or(|c| c.is_whitespace() || ";&|(".contains(c));
        let evaluates = ["eval ", "eval\t"].into_iter().any(|word| stands(line, word, begins));
        evaluates || gives_a_shell_a_value(line) || sends_a_value(line) || writes_a_script(line)
    })
}

/// The texts between double quotes that hold a variable, each with what follows it.
fn texts_with_a_variable(line: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find('"') {
        let inner = &rest[start + 1..];
        let mut escaped = false;
        let end = inner.char_indices().find(|(_, c)| {
            let ends = *c == '"' && !escaped;
            escaped = *c == '\\' && !escaped;
            ends
        });
        let Some((end, _)) = end else { break };
        if has_a_variable(&inner[..end]) {
            found.push((&inner[..end], &inner[end + 1..]));
        }
        rest = &inner[end + 1..];
    }
    found
}

/// `$NAME`, `${NAME}`, `$(command)`, but not `\$NAME`, which the other shell fills in.
fn has_a_variable(text: &str) -> bool {
    text.match_indices('$').any(|(at, _)| !text[..at].ends_with('\\') && text[at + 1..].starts_with(|c: char| is_word_sign(c) || "{(@*".contains(c)))
}

fn gives_a_shell_a_value(line: &str) -> bool {
    let mut rest = line;
    while let Some(at) = rest.find("sh ") {
        let name = rest[..at + 2].rsplit(|c: char| c.is_whitespace() || "(\"'/;&|".contains(c)).next().unwrap_or_default();
        rest = &rest[at + 3..];
        if !is_a_shell(name) {
            continue;
        }
        let mut words = rest.trim_start();
        while let Some((word, more)) = words.split_once(' ').filter(|(word, _)| word.starts_with('-')) {
            words = more.trim_start();
            if word.ends_with('c') && !word.starts_with("--") && words.starts_with('"') {
                if texts_with_a_variable(words).first().is_some_and(|(text, _)| words[1..].starts_with(text)) {
                    return true;
                }
                break;
            }
        }
    }
    false
}

fn sends_a_value(line: &str) -> bool {
    let begins = |c: Option<char>| !c.is_some_and(|c| is_word_sign(c) || "-./".contains(c));
    let senders = ["ssh ", "on_server ", "adb shell ", "docker exec ", "osascript ", "powershell ", "powershell.exe "];
    let sent = senders.into_iter().filter_map(|word| line.match_indices(word).find(|(at, _)| begins(line[..*at].chars().next_back())).map(|(at, _)| &line[at..]));
    sent.flat_map(texts_with_a_variable).any(|(text, behind)| {
        let behind = behind.trim_start();
        text.contains(char::is_whitespace) && (behind.is_empty() || behind.starts_with(['<', '>', '|', '&', ';', ')']))
    })
}

/// `ssh host "bash -s" <<END` and `cat > hook.sh <<END`. With `<<'END'` the shell fills in nothing.
fn writes_a_script(line: &str) -> bool {
    let Some((before, behind)) = line.split_once("<<") else { return false };
    if !behind.trim_start_matches('-').trim_start().starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return false;
    }
    let words = before.split(|c: char| c.is_whitespace() || ";|&(\"".contains(c));
    let to_a_program = before.contains(' ') && words.clone().any(|word| is_a_shell(word) || matches!(word, "ssh" | "python" | "python3" | "perl" | "node"));
    to_a_program || words.filter(|word| !word.is_empty()).next_back().is_some_and(|file| [".sh", ".py", ".js", ".ps1"].iter().any(|end| file.ends_with(end)))
}

/// `execSync(text)`, `{ shell: true }`, `new Function(text)`, `eval(text)`.
pub fn javascript(text: &str) -> Vec<Line> {
    lines(text, &["//", "*"], |line| {
        let is_the_function = |c: Option<char>| !c.is_some_and(|c| is_word_sign(c) || ".\"'".contains(c));
        let runs_text = line.contains("shell: true") || line.contains("new Function(") || stands(line, "execSync(", is_the_function);
        runs_text || (stands(line, "eval(", is_the_function) && !line.contains("async eval("))
    })
}

pub fn php(text: &str) -> Vec<Line> {
    lines(text, &["//", "*", "#"], |line| {
        let is_the_function = |c: Option<char>| !c.is_some_and(|c| is_word_sign(c) || ">:$\\'\"".contains(c));
        let functions = ["eval(", "shell_exec(", "passthru(", "system(", "popen(", "proc_open(", "exec(", "create_function("];
        // `function exec($x) {` gives a function of ours that name
        let calls = functions.into_iter().fold(line.to_string(), |rest, name| rest.replace(&format!("function {name}"), ""));
        functions.into_iter().any(|name| stands(&calls, name, is_the_function))
    })
}

pub fn powershell(text: &str) -> Vec<Line> {
    lines(text, &["#"], |line| line.contains("Invoke-Expression") || line.split(|c: char| !is_word_sign(c)).any(|word| word == "iex"))
}
