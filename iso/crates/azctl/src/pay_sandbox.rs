//! `azctl pay-sandbox [--port 8784] [--webhook-url URL]`: the payment sandbox of the local stack
//! (`azul-pay-sandbox`), started by `azctl dev up` like the mock ACME CA. Its providers use the
//! sandbox's own test keys, which the dev token server is given (`dev::token_command`).

pub fn main(args: Vec<String>) -> i32 {
    let mut cfg = azul_pay_sandbox::Config::default();
    let mut i = 0;
    while let Some(flag) = args.get(i) {
        let Some(value) = args.get(i + 1) else {
            eprintln!("pay-sandbox: {flag} needs a value");
            return 2;
        };
        match flag.as_str() {
            "--port" => match value.parse() {
                Ok(p) => cfg.port = p,
                Err(_) => {
                    eprintln!("pay-sandbox: --port: not a port: {value}");
                    return 2;
                }
            },
            "--webhook-url" => cfg.webhook_url = value.clone(),
            other => {
                eprintln!("pay-sandbox: unknown argument {other}");
                return 2;
            }
        }
        i += 2;
    }
    match azul_pay_sandbox::start(cfg) {
        Ok(running) => {
            println!(
                "payment sandbox (test cards and test IBANs only, this computer only) on {}",
                running.base_url()
            );
            running.wait();
            0
        }
        Err(e) => {
            eprintln!("pay-sandbox: {e}");
            1
        }
    }
}
