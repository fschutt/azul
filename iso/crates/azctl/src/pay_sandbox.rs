//! `azctl pay-sandbox [--port 8784] [--webhook-url URL] [--local-test-stack]`: the payment
//! sandbox of the local stack (`azul-pay-sandbox`), started by `azctl dev up` like the mock ACME
//! CA. Its providers use the sandbox's own test keys, which the dev token server is given
//! (`dev::token_command`). A release build starts it only for the local test stack, which says
//! so with `--local-test-stack` (`dev::sandbox_command` does); loopback only and test data only
//! hold either way.

/// The sandbox's config from the command's arguments (after `pay-sandbox`).
pub(crate) fn config(args: &[String]) -> Result<azul_pay_sandbox::Config, String> {
    let mut cfg = azul_pay_sandbox::Config::default();
    let mut i = 0;
    while let Some(flag) = args.get(i) {
        // the one switch without a value
        if flag == "--local-test-stack" {
            cfg.local_test_stack = true;
            i += 1;
            continue;
        }
        let Some(value) = args.get(i + 1) else {
            return Err(format!("{flag} needs a value"));
        };
        match flag.as_str() {
            "--port" => {
                cfg.port = value
                    .parse()
                    .map_err(|_| format!("--port: not a port: {value}"))?;
            }
            "--webhook-url" => cfg.webhook_url = value.clone(),
            other => return Err(format!("unknown argument {other}")),
        }
        i += 2;
    }
    Ok(cfg)
}

pub fn main(args: Vec<String>) -> i32 {
    let cfg = match config(&args) {
        Ok(cfg) => cfg,
        Err(e) => {
            errln!("pay-sandbox: {e}");
            return 2;
        }
    };
    match azul_pay_sandbox::start(cfg) {
        Ok(running) => {
            outln!(
                "payment sandbox (test cards and test IBANs only, this computer only) on {}",
                running.base_url()
            );
            running.wait();
            0
        }
        Err(e) => {
            errln!("pay-sandbox: {e}");
            1
        }
    }
}
