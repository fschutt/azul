//! The arguments of a command line: a flag that stands alone is taken out of the list, and a flag with a value takes the next word.

/// Takes `flag` out of the arguments; whether it was there.
pub fn take_flag(args: &mut Vec<String>, flag: &str) -> bool {
    let count = args.len();
    args.retain(|a| a != flag);
    args.len() != count
}

/// The words of a command line, read one after the other; a flag that takes a value asks for the next word.
pub struct Cursor<'a> {
    words: std::slice::Iter<'a, String>,
}

impl<'a> Cursor<'a> {
    pub fn new(args: &'a [String]) -> Cursor<'a> {
        Cursor { words: args.iter() }
    }

    /// The word after `flag`, or the sentence that names the flag.
    pub fn value(&mut self, flag: &str) -> Result<String, String> {
        self.words.next().cloned().ok_or_else(|| format!("{flag} needs a value"))
    }
}

impl<'a> Iterator for Cursor<'a> {
    type Item = &'a String;

    fn next(&mut self) -> Option<&'a String> {
        self.words.next()
    }
}

#[cfg(test)]
#[path = "args_test.rs"]
mod tests;
