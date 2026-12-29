//! The try of the walls when azrun starts, on a Mac and on Windows: a program behind them does what an app may do, and then wants what it must not have.
//! Each thing that it gets is one line, for example `reads the files of others`. Without a good end of this try no app starts.

/// What an app may do.
pub static READS_ITS_OWN: &str = "reads its own";
pub static WRITES_ITS_OWN: &str = "writes its own";

/// What is wrong when the program said `said`. `wanted` is all that it may get, and all of that it has to get. `walls` is what stands around it, for the
/// sentence: "the sandbox of this Mac".
///
/// # Errors
///
/// A sentence that names what is missing or does not hold.
pub fn judge(walls: &str, said: &str, wanted: &[&str]) -> Result<(), String> {
    let got: Vec<&str> = said.lines().collect();
    if let Some(too_much) = got.iter().find(|line| !wanted.contains(line)) {
        return Err(format!("{walls} does not hold: a program behind it {too_much}"));
    }
    match wanted.iter().find(|line| !got.contains(line)) {
        Some(missing) => Err(format!("no program works behind {walls}: it never {missing}")),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "walls_try_test.rs"]
mod tests;
