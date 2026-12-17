//! The arguments of a command line: a flag that stands alone is taken out of the list.

/// Takes `flag` out of the arguments; whether it was there.
pub fn take_flag(args: &mut Vec<String>, flag: &str) -> bool {
    let count = args.len();
    args.retain(|a| a != flag);
    args.len() != count
}

#[cfg(test)]
#[path = "args_test.rs"]
mod tests;
