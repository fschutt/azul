//! The name of a network. It is a word of the person's own choosing (`home`, `office`), compared in lower case, and it is also
//! a folder name on every system, so the rules are strict and each refusal says what to type instead.

/// The most characters of a name.
pub const MAX_LEN: usize = 32;
/// The name that a machine with a list that has no name gets.
pub const DEFAULT_NAME: &str = "mesh";
/// The hosted network of Azlin: a name that opens later.
pub const HOSTED: &str = "ci.azlin.io";
const HOSTED_SUFFIX: &str = ".azlin.io";

/// The one line that every refusal of a hosted name says.
pub const HOSTED_LINE: &str = "ci.azlin.io and every name that ends in .azlin.io belong to the hosted network of Azlin, which opens later; choose another name, for example home or office";

/// The names of devices in Windows: a folder of this name cannot be made there, so no system takes them.
static DEVICE_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7",
    "lpt8", "lpt9",
];

/// Whether the name is the hosted network of Azlin or one below it (compared in lower case).
pub fn is_hosted(name: &str) -> bool {
    let name = name.to_lowercase();
    name == HOSTED || name.ends_with(HOSTED_SUFFIX)
}

/// The text of a name for a message: cut at 40 characters.
fn shown(name: &str) -> String {
    let cut: String = name.chars().take(40).collect();
    if cut.chars().count() < name.chars().count() {
        format!("{cut}...")
    } else {
        cut
    }
}

/// The name in lower case when it is a good name for a network; a sentence that says what to type otherwise.
pub fn check(raw: &str) -> Result<String, String> {
    let name = raw.to_lowercase();
    if name.is_empty() {
        return Err("a network has a name of at least one character: azci network create home".to_string());
    }
    if is_hosted(&name) {
        return Err(HOSTED_LINE.to_string());
    }
    let length = name.chars().count();
    if length > MAX_LEN {
        return Err(format!("the name {} has {length} characters; a network name has {MAX_LEN} at the most", shown(&name)));
    }
    if name == "." || name == ".." || name.contains('/') || name.contains('\\') {
        return Err(format!("{} is a path; a network name is one word of letters, digits, hyphens and dots", shown(&name)));
    }
    if let Some(bad) = name.chars().find(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-' || *c == '.')) {
        return Err(format!("the character {bad:?} is in {}; a network name is made of letters, digits, hyphens and dots", shown(&name)));
    }
    let edge = |c: char| c == '-' || c == '.';
    if name.starts_with(edge) || name.ends_with(edge) {
        return Err(format!("{} starts or ends with a dot or a hyphen; a network name starts and ends with a letter or a digit", shown(&name)));
    }
    if name.contains("..") {
        return Err(format!("{} has two dots in a row; a network name has single dots between its parts", shown(&name)));
    }
    let first = name.split('.').next().unwrap_or("");
    if DEVICE_NAMES.contains(&first) {
        return Err(format!("{first} is the name of a device in Windows, where no folder can have it; choose another name, for example home"));
    }
    Ok(name)
}

#[cfg(test)]
#[path = "names_test.rs"]
mod tests;
