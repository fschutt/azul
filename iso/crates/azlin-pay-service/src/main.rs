//! In the sandbox: the functions of the site. On a computer: `azlin-pay check azproxy.json` says whether a site gives each
//! function what it needs, and no more.

#![forbid(unsafe_code)]

#[cfg(target_family = "wasm")]
fn main() {
    // The error output of a function is a line of the log of the site.
    azlin_token::set_log_sink(|line| eprintln!("{line}"));
    azlin_fn::serve(azlin_pay_service::answer);
}

#[cfg(not(target_family = "wasm"))]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let [check, file] = args.as_slice() else {
        eprintln!("azlin-pay check azproxy.json");
        return ExitCode::from(2);
    };
    if check != "check" {
        eprintln!("azlin-pay has only the command check, not {check}");
        return ExitCode::from(2);
    }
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
