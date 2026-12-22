//! Mail addresses as keys and signatures are compared with them: strict on purpose. An address that
//! programs could read in two ways is no address here, and nothing is signed by it.

/// `local@domain` in the form addresses are compared in: ASCII letters lowered (Autocrypt level 1,
/// section 2.1). `None` for anything that is not one plain address.
#[must_use]
pub fn normal(address: &str) -> Option<String> {
    // Blank and tab only: with any other blank of Unicode behind it, it is an address of another domain.
    let address = address.trim_matches([' ', '\t', '\r', '\n']);
    if address.len() > 254 {
        return None;
    }
    let (local, domain) = address.split_once('@')?;
    let local_ok = !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local.chars().all(|c| if c.is_ascii() { c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.".contains(c) } else { c.is_alphanumeric() });
    let domain_ok = domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| if c.is_ascii() { c.is_ascii_alphanumeric() || c == '-' } else { c.is_alphanumeric() })
    });
    // The Kelvin sign is a letter whose small form is the `k` of ASCII: two addresses would be one.
    let is_two = address.chars().any(|c| !c.is_ascii() && c.to_lowercase().any(|small| small.is_ascii()));
    (local_ok && domain_ok && !is_two).then(|| address.to_lowercase())
}

/// Whether two addresses are the same mailbox.
#[must_use]
pub fn same(a: &str, b: &str) -> bool {
    matches!((normal(a), normal(b)), (Some(a), Some(b)) if a == b)
}

/// The address of a `From` field that names exactly one mailbox: `Ada <ada@example.org>` or
/// `ada@example.org`. `None` for two of them, for a group, or for a value that breaks the grammar.
#[must_use]
pub fn single(value: &str) -> Option<String> {
    let mut outside = String::new();
    let mut inside: Option<String> = None;
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => {
                        chars.next()?;
                    }
                    _ => {}
                }
            },
            '(' => {
                let mut depth = 1usize;
                while depth > 0 {
                    match chars.next()? {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        '\\' => {
                            chars.next()?;
                        }
                        _ => {}
                    }
                }
            }
            '<' => {
                if inside.is_some() {
                    return None;
                }
                let mut address = String::new();
                loop {
                    match chars.next()? {
                        '>' => break,
                        c => address.push(c),
                    }
                }
                inside = Some(address);
            }
            ',' | ';' | ':' | '>' => return None,
            c => outside.push(c),
        }
    }
    match inside {
        Some(address) => normal(&address),
        None => normal(&outside),
    }
}

/// The address of a key's user ID: `Ada Lovelace <ada@example.org>`, or the address alone.
/// What stands in front is the name the key's owner chose and proves nothing.
#[must_use]
pub fn of_user_id(user_id: &str) -> Option<String> {
    let user_id = user_id.trim();
    match user_id.strip_suffix('>') {
        Some(open) => {
            let (_, address) = open.rsplit_once('<')?;
            normal(address)
        }
        None => normal(user_id),
    }
}

#[cfg(test)]
#[path = "address_test.rs"]
mod address_test;
