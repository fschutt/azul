//! `<program> skill claude [--to FILE]`: the text of the skill that tells an agent how to use the program, printed, or written to a file that
//! does not exist yet, in folders that are made when they are missing (an existing file is never replaced). The text is the program's own; the verb and its answers are the same in all of them.

use std::{fs, io::Write};

/// What the verb answers: the text to print. `verb` is the word the user typed (`skill`, or the old `install` of azci), so that the usage line
/// says what was typed.
pub fn command(program: &str, verb: &str, skill: &str, args: &[String]) -> Result<String, String> {
    let usage = format!("usage: {program} {verb} claude [--to FILE]");
    match args {
        [target] if target == "claude" => Ok(skill.trim_end().to_string()),
        [target, flag, file] if target == "claude" && flag == "--to" => {
            // the folders of the place where the agent reads its skills may be missing
            if let Some(parent) = std::path::Path::new(file).parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(file)
                .map_err(|e| format!("{file}: {e} (an existing file is never replaced)"))?;
            out.write_all(skill.as_bytes()).map_err(|e| format!("{file}: {e}"))?;
            Ok(format!("the skill of {program} is in {file}"))
        }
        [target, ..] if target != "claude" => Err(format!("{target}: only claude is built\n{usage}")),
        _ => Err(usage),
    }
}

#[cfg(test)]
#[path = "skill_test.rs"]
mod tests;
