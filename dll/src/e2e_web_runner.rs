//! Embedded web-e2e executor.
//!
//! When `AZ_BACKEND` is an `http(s)://` URL and `AZ_E2E` is set, extracts the build-time
//! brotli bundle (`scripts/e2e-web`) to a content-hashed temp dir, runs `run.mjs` under
//! node/bun/deno (`AZ_E2E_RUNTIME` overrides), and exits with its status code.
//! Dependency-free (TLV + FNV) so it builds into every flavor.

use azlin_run_program::{End, Env, Input, Output, Program, Run, Time, SYSTEM};

/// FNV-1a 64-bit hash of the bundle for the extraction directory name so unchanged bundles reuse cached files.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

fn extract_bundle() -> Result<std::path::PathBuf, String> {
    const BUNDLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/e2e_web_bundle.br"));
    let mut tlv = Vec::new();
    brotli_decompressor::BrotliDecompress(&mut &BUNDLE[..], &mut tlv)
        .map_err(|e| format!("bundle decompress failed: {e:?}"))?;

    let dir = std::env::temp_dir().join(format!("azul-e2e-web-{:016x}", fnv1a64(BUNDLE)));
    let marker = dir.join(".complete");
    if marker.exists() {
        return Ok(dir);
    }
    let mut p = 0usize;
    let read_u32 = |b: &[u8], p: &mut usize| -> Result<usize, String> {
        let v = u32::from_le_bytes(
            b.get(*p..*p + 4)
                .ok_or("bundle truncated")?
                .try_into()
                .unwrap(),
        ) as usize;
        *p += 4;
        Ok(v)
    };
    while p < tlv.len() {
        let plen = read_u32(&tlv, &mut p)?;
        let rel = std::str::from_utf8(tlv.get(p..p + plen).ok_or("bundle truncated")?)
            .map_err(|_| "bundle path not utf-8".to_string())?
            .to_string();
        p += plen;
        let clen = read_u32(&tlv, &mut p)?;
        let content = tlv.get(p..p + clen).ok_or("bundle truncated")?;
        p += clen;
        if rel.contains("..") {
            return Err(format!("refusing bundle path {rel:?}"));
        }
        let dst = dir.join(&rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&dst, content).map_err(|e| e.to_string())?;
    }
    std::fs::write(&marker, b"").map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Probe order mirrors ubiquity; each candidate must answer `--version`. `AZ_E2E_RUNTIME`
/// (`ShellSettings::e2e_runtime`) names the runtime instead.
fn pick_runtime(
    shell: &crate::desktop::shell_settings::ShellSettings,
) -> Option<(String, Vec<String>)> {
    if let Some(rt) = shell.e2e_runtime.clone() {
        let extra = if rt.contains("deno") {
            vec!["run".into(), "-A".into()]
        } else {
            vec![]
        };
        return Some((rt, extra));
    }
    for (cand, extra) in [
        ("node", vec![]),
        ("bun", vec![]),
        ("deno", vec!["run".to_string(), "-A".to_string()]),
    ] {
        let version = Run::new(Program::on_path(cand), ["--version"], Env::ours(&[SYSTEM]), Time::AtMost(std::time::Duration::from_secs(10)));
        if version.run().is_ok_and(|ran| ran.went_well()) {
            return Some((cand.to_string(), extra));
        }
    }
    None
}

/// Runs the embedded web harness and exits with its status when `AZ_E2E` is set and `AZ_BACKEND` is an `http(s)://` URL.
/// No-op for all other configurations (including `AZ_BACKEND=headless`).
pub fn maybe_run_and_exit(shell: &crate::desktop::shell_settings::ShellSettings) {
    let Some(e2e) = shell.e2e_script.clone() else {
        return;
    };
    let backend = shell.backend.clone().unwrap_or_default();
    if !(backend.starts_with("http://") || backend.starts_with("https://")) {
        return;
    }

    let dir = match extract_bundle() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error: web-e2e bundle extraction failed: {e}");
            std::process::exit(2);
        }
    };
    let Some((rt, extra)) = pick_runtime(shell) else {
        eprintln!(
            "error: no JS runtime found for the web-e2e executor — install node, bun, or deno (or \
             set AZ_E2E_RUNTIME to a binary path)."
        );
        std::process::exit(2);
    };
    let run_mjs = dir.join("run.mjs");
    eprintln!(
        "[azul-e2e] executing embedded web harness via {rt}: AZ_BACKEND={backend} AZ_E2E={e2e}"
    );
    // Node starts itself again with --experimental-websocket where that is needed.
    let env = Env::WholeOfThePerson { because: "run.mjs reads AZ_BACKEND, AZ_E2E and its other settings there, as this program does" };
    let words = extra.iter().map(std::ffi::OsStr::new).chain([run_mjs.as_os_str()]);
    let because = "each test in it has a limit of its own";
    let run = Run::new(Program::named(&rt), words, env, Time::NoLimit { because }).input(Input::Ours).out(Output::Ours).err(Output::Ours);
    match run.run() {
        Ok(ran) => std::process::exit(match ran.end {
            End::Code(code) => code,
            _ => 2,
        }),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    }
}
