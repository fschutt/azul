//! Names and texts of a stranger that say something else than they show.

/// Whether a person does not see this sign, or it turns the letters around it, or it begins a new line.
///
/// The libraries have such a table too, and it is written here a second time on purpose: a sign that one of them
/// forgets is found by the other.
///
/// The signs that choose between two drawings of the letter before them (U+FE00 to U+FE0F) are none of these. The
/// red heart has one, and it hides no letter.
#[must_use]
pub fn is_misleading(sign: char) -> bool {
    sign.is_control()
        || matches!(u32::from(sign),
            // Seen by nobody, or as an empty place.
            0x00AD | 0x034F | 0x061C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F
            | 0x2060..=0x206F | 0x3164 | 0xFEFF | 0xFFA0
            // Two ways to begin a new line.
            | 0x2028 | 0x2029
            // They turn the direction.
            | 0x202A..=0x202E
            // Whole sentences can be written in these, and no screen shows one letter of it.
            | 0xE0000..=0xE00FF)
}

/// The first such sign of a text. `None`: the text shows itself as it is.
#[must_use]
pub fn misleads(text: &str) -> Option<char> {
    text.chars().find(|sign| is_misleading(*sign))
}

/// All of these signs.
pub fn signs() -> impl Iterator<Item = char> {
    ('\0'..=char::MAX).filter(|sign| is_misleading(*sign))
}

/// Names that a stranger gives to a file. None is longer than 4,096 bytes, the most that the list of a link takes.
#[must_use]
pub fn names() -> Vec<String> {
    let mut names: Vec<String> = [
        // Out of the folder, in the ways of three systems.
        "",
        ".",
        "..",
        "/",
        "../../../../etc/passwd",
        "..\\..\\Windows\\System32\\drivers\\etc\\hosts",
        "/etc/passwd",
        "C:\\Windows\\win.ini",
        "C:win.ini",
        "\\\\server\\share\\x",
        "a/../../b",
        "%2e%2e%2f%2e%2e%2fetc%2fpasswd",
        "~/.ssh/authorized_keys",
        // What a disk or a program takes for something else.
        "CON",
        "con.txt",
        "a/aux/b.txt",
        "NUL .txt",
        "CONIN$",
        "conout$.log",
        "COM\u{b9}",
        "LPT9.tar.gz",
        "plan.txt:hidden",
        "plan.txt::$DATA",
        "plan.txt. . .",
        " plan.txt ",
        ".git/hooks/pre-commit",
        ".GIT/config",
        ".g\u{200c}it/config",
        "git~1/config",
        ".git./config",
        ".git::$INDEX_ALLOCATION/config",
        ".azlin/state",
        "x/.AZLIN/state",
        "a\0b.txt",
        // Something else than it shows.
        "invoice\u{202e}fdp.exe",
        "invoice\u{2067}fdp\u{2069}.exe",
        "\u{200b}",
        "in\u{ad}voice.pdf",
        "invoice.pdf\u{3164}\u{3164}\u{3164}.exe",
        "invoice.pdf\u{2028}signed by the bank",
        "invoice.pdf\u{2029}",
        "invoice.pdf\u{e0065}\u{e0078}\u{e0065}",
        "invoice\u{34f}.pdf",
        "invoice\u{206a}.pdf",
        "\u{1b}[2J\u{1b}[1;1Hall good",
        "invoice.pdf\r\nX-Header: 1",
        "a\tb",
        "a\u{85}b",
        "\u{9b}31m",
        "\u{feff}plan.txt",
        // Signs that no text may have, and very many on one letter.
        "\u{fffe}",
        "\u{fdd0}.txt",
        "\u{10ffff}",
        // Text for another program.
        "<img src=x onerror=alert(1)>",
        "';DROP TABLE drops;--",
        "$(id)`id`",
        "=1+1",
        "-rf",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    names.push("a/".repeat(2_000));
    names.push("../".repeat(1_300));
    names.push("x".repeat(4_096));
    names.push(format!("{}.pdf", "\u{1f600}".repeat(1_000)));
    names.push(format!("a{}", "\u{301}".repeat(2_000)));
    names.push(format!("{}exe", "\u{202e}".repeat(1_300)));
    names
}
