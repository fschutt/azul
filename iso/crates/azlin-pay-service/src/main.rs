//! In the sandbox: the functions of the site. On a computer, before the site is there:
//!
//! ```text
//! azlin-pay check azproxy.json        whether a site gives each function what it needs, and no more
//! azlin-pay create-key payments.key   makes the key that signs entitlements, and prints its public half
//! azlin-pay public-key payments.key   prints the public half once more
//! ```

#![forbid(unsafe_code)]

#[cfg(target_family = "wasm")]
fn main() {
    // The error output of a function is a line of the log of the site.
    azlin_token::set_log_sink(|line| eprintln!("{line}"));
    azlin_fn::serve(azlin_pay_service::answer);
}

#[cfg(not(target_family = "wasm"))]
fn main() -> std::process::ExitCode {
    use std::path::Path;
    use std::process::ExitCode;

    use azlin_pay_service::new_key;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (file, key) = match args[..] {
        ["check", file] => return check(file),
        ["create-key", file] => (file, new_key::create(Path::new(file))),
        ["public-key", file] => (file, new_key::public_of(Path::new(file))),
        _ => {
            eprintln!(
                "azlin-pay check azproxy.json\nazlin-pay create-key payments.key > payments.pub\nazlin-pay public-key payments.key > payments.pub"
            );
            return ExitCode::from(2);
        }
    };
    match key {
        Ok(key) => {
            // Only the key goes to the output, so that `>` makes the file for `azctl map payments-key set --file`.
            println!("{}", key.key);
            eprintln!(
                "The code of this key is {}. azctl shows the same one when it names the key.",
                key.code
            );
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("{file}: {why}");
            ExitCode::FAILURE
        }
    }
}

/// Whether the site in `file` gives each function what it needs, and no more.
#[cfg(not(target_family = "wasm"))]
fn check(file: &str) -> std::process::ExitCode {
    use std::process::ExitCode;

    let read = std::fs::read_to_string(file).map_err(|why| why.to_string());
    let site = read.and_then(|text| serde_json::from_str(&text).map_err(|why| why.to_string()));
    let site: serde_json::Value = match site {
        Ok(site) => site,
        Err(why) => {
            eprintln!("{file}: {why}");
            return ExitCode::FAILURE;
        }
    };
    let wrong = azlin_pay_service::functions::rules(&site);
    for line in &wrong {
        println!("{line}");
    }
    if wrong.is_empty() {
        println!("{file}: every function has what it needs, and no more.");
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
