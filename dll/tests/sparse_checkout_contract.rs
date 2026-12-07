//! Contract test ensuring every script invoked by `deploy_pages` in `.github/workflows/rust.yml`
//! appears in its `sparse-checkout` list.
//!
//! Because `deploy_pages` uses `sparse-checkout-cone-mode: false`, any omitted script is absent from
//! the runner workspace at deploy time (either failing the job or silently skipping under `|| true`).

const WORKFLOW: &str = include_str!("../../.github/workflows/rust.yml");

/// The text of the `deploy_pages` job, up to the next job. Other jobs (release_gate) have a sparse checkout of their own.
fn deploy_pages_region() -> &'static str {
    let start = WORKFLOW
        .find("\n  deploy_pages:")
        .expect("deploy_pages job must exist");
    let body = &WORKFLOW[start + 1..];
    let end = body
        .match_indices("\n  ")
        .filter(|(i, _)| {
            let after = &body[i + 3..];
            let key: String = after.chars().take_while(|c| *c != '\n').collect();
            // a sibling job key: two-space indent, ends in ':', no leading '-'
            !key.starts_with('-')
                && !key.starts_with('#')
                && key.ends_with(':')
                && !key.contains(' ')
                && *i > 0
        })
        .map(|(i, _)| i)
        .next()
        .unwrap_or(body.len());
    &body[..end]
}

/// The `sparse-checkout:` block belonging to deploy_pages' checkout step.
fn sparse_paths() -> Vec<String> {
    let region = deploy_pages_region();
    let at = region
        .find("sparse-checkout: |")
        .expect("deploy_pages must declare a sparse-checkout block");
    let rest = &region[at..];
    let end = rest
        .find("sparse-checkout-cone-mode:")
        .expect("the block must be terminated by the cone-mode key");
    rest[..end]
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Extracts `scripts/<name>` targets invoked by `python3`/`bash`/`sh`/`./` within `deploy_pages`.
fn scripts_invoked_after_deploy_pages() -> Vec<String> {
    // Restrict scan to `deploy_pages` so scripts used only by later full-checkout jobs are excluded.
    let region = deploy_pages_region();
    let mut out = Vec::new();
    for line in region.lines() {
        let t = line.trim();
        if t.starts_with('#') {
            continue;
        }
        for pat in [
            "python3 scripts/",
            "bash scripts/",
            "sh scripts/",
            "./scripts/",
        ] {
            if let Some(i) = t.find(pat) {
                let tail = &t[i + pat.len()..];
                let name: String = tail
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
                    .collect();
                if !name.is_empty() {
                    let full = format!("scripts/{name}");
                    if !out.contains(&full) {
                        out.push(full);
                    }
                }
            }
        }
    }
    out
}

#[test]
fn deploy_pages_checks_out_every_script_it_runs() {
    let listed = sparse_paths();
    let invoked = scripts_invoked_after_deploy_pages();
    assert!(
        !invoked.is_empty(),
        "found no scripts invoked in the deploy_pages region — the matcher is probably broken, \
         which would make this test silently vacuous"
    );

    let missing: Vec<&String> = invoked.iter().filter(|s| !listed.contains(s)).collect();
    assert!(
        missing.is_empty(),
        "deploy_pages runs {missing:?} by path but does not check them out.\n\nThat job uses \
         `sparse-checkout-cone-mode: false`, so a file not named in the sparse-checkout list is \
         ABSENT from the workspace. The step will fail with \"No such file or directory\" on a \
         real deploy — or, if it is guarded by `|| true`, pass while doing nothing at all, which \
         is how the registry mirrors were dead for two months behind a green deploy.\n\nCurrently \
         checked out: {listed:?}"
    );
}
